use glass_core::config::AppConfig;
use glass_core::GlassCore;
use serde_json::{json, Value};

fn extract_jsonrpc_body(raw: &str) -> Value {
    // Streamable HTTP may return either direct JSON or `event: message\ndata: {...}` SSE frame
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).expect("parse direct jsonrpc");
    }
    for line in trimmed.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let d = data.trim();
            if d.starts_with('{') {
                return serde_json::from_str(d).expect("parse sse jsonrpc");
            }
        }
    }
    panic!("Unexpected MCP HTTP body: {raw}");
}

#[tokio::test]
async fn gate3_rmcp_streamable_http_end_to_end() {
    let tmp_dir = std::env::temp_dir().join(format!("glassroom_gate3_{}", uuid::Uuid::new_v4()));
    let db_path = tmp_dir.join("glassroom.db");
    let cfg = AppConfig::default();

    let core = GlassCore::with_paths(cfg, &db_path)
        .await
        .expect("init glass-core");
    let endpoint = core.start_mcp(0).await.expect("bind ephemeral mcp server");

    let client = reqwest::Client::new();

    // 1. Initialize Streamable HTTP MCP session
    let init_resp = client
        .post(&endpoint)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "gate3-test-client", "version": "1.0.0" }
            }
        }))
        .send()
        .await
        .expect("mcp initialize");
    assert!(
        init_resp.status().is_success(),
        "initialize HTTP {}",
        init_resp.status()
    );
    let session_id = init_resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let init_body = extract_jsonrpc_body(&init_resp.text().await.unwrap());
    assert!(init_body.get("result").is_some(), "init body: {init_body}");

    // Helper for subsequent session-aware JSON-RPC calls
    let call_rpc = |id: u64, method: &str, params: Value| {
        let client = client.clone();
        let endpoint = endpoint.clone();
        let sid = session_id.clone();
        let method = method.to_string();
        async move {
            let mut req = client
                .post(&endpoint)
                .header("Accept", "application/json, text/event-stream")
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": method,
                    "params": params,
                }));
            if let Some(s) = sid {
                req = req.header("mcp-session-id", s);
            }
            let resp = req.send().await.expect("mcp call");
            assert!(resp.status().is_success(), "{method} HTTP {}", resp.status());
            extract_jsonrpc_body(&resp.text().await.unwrap())
        }
    };

    // Send notifications/initialized
    let mut notif = client
        .post(&endpoint)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }));
    if let Some(s) = &session_id {
        notif = notif.header("mcp-session-id", s);
    }
    let _ = notif.send().await;

    // 2. Verify all 5 tools are listed
    let tools_resp = call_rpc(2, "tools/list", json!({})).await;
    let tools = tools_resp
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .expect("tools array");
    let tool_names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    for expected in [
        "list_local_models",
        "delegate_local_task",
        "start_local_job",
        "get_local_job_status",
        "get_active_runs",
    ] {
        assert!(
            tool_names.contains(&expected),
            "Missing MCP tool {expected}; got {tool_names:?}"
        );
    }

    // 3. Call list_local_models
    let models_call = call_rpc(
        3,
        "tools/call",
        json!({ "name": "list_local_models", "arguments": {} }),
    )
    .await;
    let models_txt = models_call
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("models text");
    let models_json: Value = serde_json::from_str(models_txt).expect("models json");
    assert_eq!(models_json["provider_mode"], "mock");
    assert_eq!(models_json["models"].as_array().unwrap().len(), 4);

    // 4. Call delegate_local_task synchronously from "neon"
    let delegate_call = call_rpc(
        4,
        "tools/call",
        json!({
            "name": "delegate_local_task",
            "arguments": {
                "caller": "neon",
                "model": "mistral-5-nano-mlx",
                "task": "Verify rmcp Streamable HTTP bridge end-to-end",
                "context": "Gate 3 automated MCP integration test",
                "tools_enabled": true
            }
        }),
    )
    .await;
    let delegate_txt = delegate_call
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("delegate text");
    let delegate_json: Value = serde_json::from_str(delegate_txt).expect("delegate json");
    assert_eq!(delegate_json["status"], "completed");
    let delegated_chat_id = delegate_json["chat_id"].as_str().unwrap().to_string();
    let output = delegate_call
        .pointer("/result/content/1/text")
        .and_then(Value::as_str)
        .expect("output text");
    assert!(!output.is_empty());

    // Confirm SQLite persisted it under origin = "neon"
    let persisted = core
        .get_chat_detail(&delegated_chat_id)
        .await
        .expect("query db")
        .expect("chat persisted");
    assert_eq!(persisted.chat.origin, "neon");
    assert_eq!(persisted.chat.status, "completed");

    // 5. Call start_local_job asynchronously from "claude" & poll get_local_job_status
    let async_call = call_rpc(
        5,
        "tools/call",
        json!({
            "name": "start_local_job",
            "arguments": {
                "caller": "claude",
                "model": "qwen4-35b-a3b-fp8",
                "task": "Async refactor verification",
                "tools_enabled": false
            }
        }),
    )
    .await;
    let async_txt = async_call
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("async text");
    let async_json: Value = serde_json::from_str(async_txt).expect("async json");
    assert_eq!(async_json["status"], "running");
    let job_id = async_json["job_id"].as_str().unwrap().to_string();

    // Poll until completed
    let mut final_phase = String::new();
    for _ in 0..40 {
        let status_call = call_rpc(
            6,
            "tools/call",
            json!({ "name": "get_local_job_status", "arguments": { "job_id": job_id } }),
        )
        .await;
        let st_txt = status_call
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap();
        let st_json: Value = serde_json::from_str(st_txt).unwrap();
        final_phase = st_json["status"].as_str().unwrap_or("").to_string();
        if final_phase == "completed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert_eq!(final_phase, "completed");

    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
