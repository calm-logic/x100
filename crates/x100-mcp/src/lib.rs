//! The builder's MCP server: everything the builder does in the app or `x100`, as tools an outside
//! agent calls, while the app watches the same project live. It is a client of the daemon like
//! the other two, through `x100-client`, and holds nothing of its own: each reading tool words
//! the state the client folds, and each acting tool is one of the daemon's methods.
//!
//! The daemon is reached on the first call, not at start, so the server answers its client at
//! once however long the daemon takes to start; a call made while it cannot be reached says why,
//! and the next call tries again.

mod calls;
mod confirm;
pub mod tools;
mod view;

use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use tokio::sync::Mutex;
use x100_client::{Client, ClientError, Options};

use crate::tools::{Args, TOOLS};

const CATCH_UP: Duration = Duration::from_secs(10);

const INSTRUCTIONS: &str = "x100 runs teams of coding agents as an organisation, and you are its \
     builder: you talk to one chief per project, which plans the work, forms a team of leads and \
     workers and reports back. Start or import a project with `new_project`, talk to the chief \
     with `send`, and follow the work with `wait`, which returns when something new happens. \
     `inbox` lists what waits for you across projects and which tool settles each item. Ids \
     carry their kind: prj_ project, msg_ message, tsk_ task (or its number, T-004), agt_ agent, \
     act_ held action, cmt_ comment, sdc_ spec document, spc_ specification, fil_ file, evi_ \
     evidence. Credentials are never shown here.";

/// The server, holding its connection to the daemon once one is made.
#[derive(Clone)]
pub struct Server {
    daemon: Arc<Daemon>,
}

struct Daemon {
    options: Options,
    client: Mutex<Option<Client>>,
    confirms: confirm::Confirmations,
}

impl Server {
    pub fn new(options: Options) -> Server {
        Server {
            daemon: Arc::new(Daemon {
                options,
                client: Mutex::new(None),
                confirms: confirm::Confirmations::default(),
            }),
        }
    }

    /// The connection, made now if there is none. Calls made while it is being made wait for it.
    async fn client(&self) -> Result<Client, String> {
        let mut held = self.daemon.client.lock().await;
        if let Some(c) = held.as_ref() {
            return Ok(c.clone());
        }
        match Client::connect(self.daemon.options.clone()).await {
            Ok(c) => {
                *held = Some(c.clone());
                Ok(c)
            }
            Err(ClientError::Mismatch(m)) => Err(format!(
                "{m}. Restart this MCP server from the same build as the daemon."
            )),
            Err(e) => Err(format!("could not reach the x100 daemon: {e}")),
        }
    }
}

fn result(text: String, is_error: bool) -> CallToolResponse {
    let content = vec![ContentBlock::text(text.trim_end())];
    if is_error {
        CallToolResult::error(content).into()
    } else {
        CallToolResult::success(content).into()
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("x100", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            TOOLS
                .iter()
                .map(|s| rmcp::model::Tool::new(s.name, s.about, tools::schema(s)))
                .collect(),
        ))
    }

    /// Every answer, a refusal included, is a tool result the model reads: a protocol error would
    /// reach it as a bare failure, without the reason.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(spec) = tools::Tool::named(&request.name) else {
            return Ok(result(format!("there is no tool `{}`", request.name), true));
        };
        let args = match Args::check(spec, request.arguments.unwrap_or_default()) {
            Ok(a) => a,
            Err(why) => return Ok(result(why, true)),
        };
        let client = match self.client().await {
            Ok(c) => c,
            Err(why) => return Ok(result(why, true)),
        };
        // A client that lost the daemon still holds its last snapshot: nothing is answered from
        // it, before the call or from one the connection went down under, such as a `wait`.
        let stale = || {
            client
                .stale()
                .map(|s| s.says(x100_client::link::RESTART_MCP))
        };
        if let Some(why) = stale() {
            return Ok(result(why, true));
        }
        // Tool arguments and answers can both depend on the snapshot. A live connection alone
        // does not say it includes writes already acknowledged to other clients.
        if let Err(error) = client.catch_up(CATCH_UP).await {
            let why = stale().unwrap_or_else(|| match error {
                ClientError::Disconnected => {
                    x100_client::link::Stale::Lost.says(x100_client::link::RESTART_MCP)
                }
                other => format!("could not catch up with the daemon: {other}"),
            });
            return Ok(result(why, true));
        }
        let answer = calls::call(&client, &self.daemon.confirms, spec.tool, &args).await;
        if let Some(why) = stale() {
            // What the call did before the connection went still happened, so it is said too.
            return Ok(result(
                match answer {
                    Ok(text) => format!("{why}\nThe call had answered, before that: {text}"),
                    Err(_) => why,
                },
                true,
            ));
        }
        Ok(match answer {
            Ok(text) => result(text, false),
            Err(why) => result(why, true),
        })
    }
}
