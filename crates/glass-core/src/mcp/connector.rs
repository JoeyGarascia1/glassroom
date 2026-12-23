//! `glassroom --mcp-stdio`: the way in for apps that start a program instead of opening an address,
//! like the normal chat in the Claude desktop app.
//!
//! It holds no state and does no work of its own. It lists the same tools as the app and passes
//! every call on to the GLASSROOM that is open. Because it can always start, it doesn't matter
//! which app is opened first.

use super::{CLAUDE_CODE_SILENT_WAIT, GlassMcpHandler, INSTRUCTIONS, err_json};
use crate::config::AppConfig;
use anyhow::Result;
use rmcp::model::{
    CallToolRequest, CallToolRequestParams, CallToolResponse, CallToolResult, ClientCapabilities,
    ClientConfig, ClientRequest, Implementation, ListToolsResult, PaginatedRequestParams,
    ProgressNotificationParam, ProgressToken, ServerCapabilities, ServerConfig, ServerResult, Tool,
};
use rmcp::service::{NotificationContext, Peer, PeerRequestOptions, RequestContext, ServiceError};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{ClientHandler, ErrorData, RoleClient, RoleServer, ServerHandler, ServiceExt};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

/// GLASSROOM runs on this Mac, so it answers at once or not at all.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct Connector {
    /// Read again for every call, since the user can change the port
    port: Arc<dyn Fn() -> u16 + Send + Sync>,
}

/// Serves the app that started this program until that app closes the connection.
pub async fn run() -> Result<()> {
    let service = Connector::new(AppConfig::saved_mcp_port)
        .serve(rmcp::transport::stdio())
        .await?;
    service.waiting().await?;
    Ok(())
}

/// Stands in for the calling app towards GLASSROOM, for the length of one call.
struct Relay {
    config: ClientConfig,
    caller: Peer<RoleServer>,
    /// Set if the calling app wants to hear about progress
    token: Option<ProgressToken>,
}

impl ClientHandler for Relay {
    fn get_info(&self) -> ClientConfig {
        self.config.clone()
    }

    async fn on_progress(
        &self,
        mut news: ProgressNotificationParam,
        _: NotificationContext<RoleClient>,
    ) {
        if let Some(token) = &self.token {
            news.progress_token = token.clone();
            let _ = self.caller.notify_progress(news).await;
        }
    }
}

impl Connector {
    pub fn new(port: impl Fn() -> u16 + Send + Sync + 'static) -> Self {
        Self {
            port: Arc::new(port),
        }
    }

    /// Every call gets a connection of its own, so GLASSROOM can be closed and opened in between.
    async fn pass_on(
        &self,
        mut request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let token = context.meta.get_progress_token();
        if token.is_none() {
            keep_wait_short(&mut request);
        }
        // GLASSROOM shows this name to the user, and knows from it how long the app can wait
        let caller = context
            .client_info()
            .unwrap_or_else(|| Implementation::new("agent", ""));
        let relay = Relay {
            config: ClientConfig::new(ClientCapabilities::default(), caller),
            caller: context.peer.clone(),
            token,
        };
        let url = format!("http://127.0.0.1:{}/mcp", (self.port)());
        let connecting = relay.serve(StreamableHttpClientTransport::from_uri(url));
        let Ok(Ok(app)) = tokio::time::timeout(CONNECT_TIMEOUT, connecting).await else {
            return Ok(err_json(json!({
                "status": "not_open",
                "error": "GLASSROOM isn't open on this Mac, so nothing was sent. Ask the user to open it, then make this call again.",
            })));
        };

        let call = ClientRequest::CallToolRequest(CallToolRequest::new(request));
        let sent = app
            .send_cancellable_request(call, PeerRequestOptions::no_options())
            .await;
        let answer = match sent {
            Ok(mut waiting) => {
                tokio::select! {
                    answer = &mut waiting.rx => answer.unwrap_or(Err(ServiceError::TransportClosed)),
                    // The calling app cancelled the call or was closed
                    _ = context.ct.cancelled() => {
                        let _ = waiting.cancel(Some("The calling app cancelled".into())).await;
                        Err(ServiceError::Cancelled { reason: None })
                    }
                }
            }
            Err(err) => Err(err),
        };
        let _ = app.cancel().await;
        match answer {
            Ok(ServerResult::CallToolResult(result)) => Ok(result),
            Err(ServiceError::McpError(err)) => Err(err),
            // The call may have arrived, so it must not be sent twice
            _ => Ok(err_json(json!({
                "status": "unknown",
                "error": "The connection to GLASSROOM broke before it answered. A task may still be running there: call get_active_runs before you send it again.",
            }))),
        }
    }
}

/// The way to GLASSROOM always asks for progress. A calling app that didn't would hear nothing, so
/// it must not wait longer than it can without a sign of life.
fn keep_wait_short(request: &mut CallToolRequestParams) {
    let most = CLAUDE_CODE_SILENT_WAIT.as_secs();
    if let Some(wait) = request.arguments.as_mut().and_then(|a| a.get_mut("wait_seconds")) {
        if wait.as_u64().is_some_and(|secs| secs > most) {
            *wait = json!(most);
        }
    }
}

impl ServerHandler for Connector {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("glassroom", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            GlassMcpHandler::tool_router().list_all(),
        ))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        GlassMcpHandler::tool_router().get(name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.pass_on(request, context).await.map(Into::into)
    }
}
