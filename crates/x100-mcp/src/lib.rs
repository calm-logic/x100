mod calls;
mod confirm;
pub mod tools;
mod view;

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use tokio::sync::Mutex;
use x100_client::{Client, ClientError, Options};

use crate::tools::{Args, TOOLS};

const INSTRUCTIONS: &str = "x100 runs teams of coding agents as an organisation, and you are its \
     builder: you talk to one project lead per project, which plans the work, delegates each piece of it to a \
     new agent and reports back. Start or import a project with `new_project`, talk to the project lead \
     with `send`, and follow the work with `wait`, which returns when something new happens. \
     `inbox` lists what waits for you across projects and which tool settles each item. Ids \
     carry their kind: prj_ project, msg_ message, tsk_ task (or its number, T-004), agt_ agent, \
     act_ held action, cmt_ comment, fil_ file, evi_ evidence. Credentials are never shown here.";

const RECHECK: std::time::Duration = std::time::Duration::from_secs(5);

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

    async fn client(&self) -> Result<Client, String> {
        let mut held = self.daemon.client.lock().await;
        if let Some(c) = held.as_ref() {
            return Ok(c.clone());
        }
        match Client::connect(self.daemon.options.clone().on_demand()).await {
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
        let stale = || {
            client
                .stale()
                .map(|s| s.says(x100_client::link::RESTART_MCP))
        };
        if client.stale().is_some()
            && let Ok(Some(still)) = tokio::time::timeout(RECHECK, client.recheck()).await
        {
            return Ok(result(still.says(x100_client::link::RESTART_MCP), true));
        }
        if let Some(why) = stale() {
            return Ok(result(why, true));
        }
        let answer = match calls::hold_what_it_reads(&client, spec, args).await {
            Ok(args) => calls::call(&client, &self.daemon.confirms, spec.tool, &args).await,
            Err(e) => Err(e.to_string()),
        };
        if let Some(why) = stale() {
            return Ok(result(
                match answer {
                    Ok(text) => format!("{why}\nThe call had answered, before that: {text}"),
                    Err(failed) => format!("{failed}\n{why}"),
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
