use std::convert::Infallible;
use std::str::FromStr;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::Service as _;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};
use x100_core::id::DriverId;

use crate::Desk;
use crate::tools::{Tool, schema};

const INSTRUCTIONS: &str = "The x100 daemon's tools. You are one agent of a team: your \
     instructions and each turn's input name your task, your id and what reached your inbox. Act \
     on the team and the project through these tools. After `report` or `wait`, end your turn.";

pub struct ToolServer {
    url: String,
    task: JoinHandle<()>,
}

impl Drop for ToolServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ToolServer {
    pub async fn start(desk: Arc<Desk>) -> std::io::Result<ToolServer> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let url = format!("http://{}", listener.local_addr()?);
        desk.listening_at(url.clone());
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true);
        let mcp = StreamableHttpService::new(
            move || {
                Ok(Session {
                    desk: Arc::clone(&desk),
                })
            },
            Arc::new(NeverSessionManager::default()),
            config,
        );
        let task = tokio::spawn(accept(listener, TowerToHyperService::new(mcp)));
        Ok(ToolServer { url, task })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}

type Mcp = TowerToHyperService<StreamableHttpService<Session, NeverSessionManager>>;
type Response = http::Response<BoxBody<Bytes, Infallible>>;

async fn accept(listener: TcpListener, mcp: Mcp) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let mcp = mcp.clone();
                    let service = hyper::service::service_fn(move |req| route(mcp.clone(), req));
                    connections.spawn(async move {
                        let _ = http1::Builder::new()
                            .serve_connection(TokioIo::new(stream), service)
                            .await;
                    });
                }
                Err(e) => eprintln!("x100: the tools server could not accept a connection: {e}"),
            },
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

#[derive(Debug, Clone)]
struct Caller {
    lease: DriverId,
    token: String,
}

async fn route(mcp: Mcp, mut req: http::Request<Incoming>) -> Result<Response, Infallible> {
    let lease = req
        .uri()
        .path()
        .strip_prefix("/connections/")
        .and_then(|rest| rest.strip_suffix("/mcp"))
        .and_then(|id| DriverId::from_str(id).ok());
    let Some(lease) = lease else {
        return Ok(plain(
            http::StatusCode::NOT_FOUND,
            "each connection's tools are at /connections/<connection id>/mcp",
        ));
    };
    let token = req
        .headers()
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_owned();
    req.extensions_mut().insert(Caller { lease, token });
    mcp.call(req).await
}

fn plain(status: http::StatusCode, body: &'static str) -> Response {
    let mut response = http::Response::new(Full::new(Bytes::from_static(body.as_bytes())).boxed());
    *response.status_mut() = status;
    response
}

struct Session {
    desk: Arc<Desk>,
}

fn caller(cx: &RequestContext<RoleServer>) -> Result<Caller, ErrorData> {
    cx.extensions
        .get::<http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Caller>())
        .cloned()
        .ok_or_else(|| ErrorData::internal_error("the request did not say who is calling", None))
}

fn listed(tool: Tool) -> rmcp::model::Tool {
    let Value::Object(schema) = schema(tool) else {
        unreachable!("every tool's schema is an object")
    };
    rmcp::model::Tool::new(tool.name(), tool.description(), schema)
}

fn result(text: String, is_error: bool) -> CallToolResponse {
    let content = vec![ContentBlock::text(text)];
    if is_error {
        CallToolResult::error(content).into()
    } else {
        CallToolResult::success(content).into()
    }
}

impl ServerHandler for Session {
    fn get_info(&self) -> ServerConfig {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("x100", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        cx: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let caller = caller(&cx)?;
        match self.desk.listing(caller.lease, &caller.token).await {
            Ok(tools) => Ok(ListToolsResult::with_all_items(
                tools.into_iter().map(listed).collect(),
            )),
            Err(why) => Err(ErrorData::invalid_request(why, None)),
        }
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        cx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let caller = caller(&cx)?;
        let Some(tool) = Tool::named(&request.name) else {
            return Ok(result(format!("there is no tool `{}`", request.name), true));
        };
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let call = match tool.parse(arguments) {
            Ok(call) => call,
            Err(_) if tool == Tool::EnvHttp => {
                return Ok(result("invalid env_http arguments".into(), true));
            }
            Err(why) => return Ok(result(why, true)),
        };
        let read = match &call {
            x100_core::tool::ToolCall::ReadFile { file } => Some(*file),
            _ => None,
        };
        let reply = match self.desk.call(caller.lease, &caller.token, call).await {
            Ok(reply) => reply,
            Err(why) => return Ok(result(why, true)),
        };
        if let Some(file) = read
            && let Some((media_type, bytes)) =
                self.desk.image(caller.lease, &caller.token, file).await
        {
            use base64::Engine as _;
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            let content = vec![
                ContentBlock::text(reply),
                ContentBlock::image(data, media_type),
            ];
            return Ok(CallToolResult::success(content).into());
        }
        Ok(result(reply, false))
    }
}
