//! Lets a pretend LM Studio that only knows `/v1/chat/completions` answer `/api/v1/chat` as well,
//! the way LM Studio 0.4.32 does it. Its answers differ in what they leave out:
//! - no reason for the end. An answer that was cut off has exactly as many tokens as were allowed
//! - `system_prompt` becomes a message of its own in front of the text
use axum::body::{Body, Bytes};
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use futures::StreamExt;
use serde_json::{Value, json};
use std::net::SocketAddr;

/// `addr` is where `app` is about to be served.
pub fn both_addresses(app: Router, addr: SocketAddr) -> Router {
    app.route("/api/v1/chat", post(move |body: Json<Value>| native(addr, body)))
}

async fn native(addr: SocketAddr, Json(ask): Json<Value>) -> Response {
    assert_eq!(ask["store"], false, "nothing may stay in LM Studio");
    let mut messages = vec![json!({"role": "user", "content": ask["input"].as_str().unwrap()})];
    if let Some(text) = ask["system_prompt"].as_str() {
        messages.insert(0, json!({"role": "system", "content": text}));
    }
    let mut old = json!({"model": ask["model"], "messages": messages, "stream": true,
        "stream_options": {"include_usage": true}, "repeat_penalty": ask["repeat_penalty"]});
    let most = ask["max_output_tokens"].as_u64();
    if let Some(most) = most {
        old["max_tokens"] = json!(most);
    }
    if let Some(level) = ask["reasoning"].as_str() {
        old["reasoning_effort"] = json!(match level {
            "off" => "none",
            "on" => "medium",
            level => level,
        });
    }
    let url = format!("http://{addr}/v1/chat/completions");
    let answer = reqwest::Client::new().post(url).json(&old).send().await.unwrap();
    if !answer.status().is_success() {
        let status = answer.status().as_u16();
        let why = answer.text().await.unwrap_or_default();
        return Response::builder().status(status).body(Body::from(why)).unwrap();
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    tokio::spawn(async move {
        let say = async |kind: &str, mut event: Value| {
            event["type"] = json!(kind);
            let text = format!("event: {kind}\ndata: {event}\n\n");
            tx.send(Ok(Bytes::from(text))).await.is_ok()
        };
        say("chat.start", json!({})).await;
        say("prompt_processing.start", json!({})).await;
        say("prompt_processing.progress", json!({"progress": 0})).await;
        let mut stream = answer.bytes_stream();
        let mut unread = String::new();
        let (mut finish, mut usage) = (None, Value::Null);
        loop {
            // The app hung up, so the model has to stop as well
            let chunk = tokio::select! {
                _ = tx.closed() => return,
                chunk = stream.next() => chunk,
            };
            match chunk {
                Some(Ok(bytes)) => unread.push_str(&String::from_utf8_lossy(&bytes)),
                Some(Err(err)) => {
                    let _ = tx.send(Err(std::io::Error::other(err))).await;
                    return;
                }
                None => break,
            }
            while let Some(end) = unread.find('\n') {
                let line: String = unread.drain(..=end).collect();
                let Some(data) = line.trim().strip_prefix("data:") else { continue };
                let Ok(part) = serde_json::from_str::<Value>(data.trim()) else { continue };
                if !part["error"].is_null() {
                    say("error", json!({"error": part["error"]})).await;
                    return;
                }
                if !part["usage"].is_null() {
                    usage = part["usage"].clone();
                }
                let choice = &part["choices"][0];
                for (field, kind) in [
                    ("reasoning_content", "reasoning.delta"),
                    ("reasoning", "reasoning.delta"),
                    ("content", "message.delta"),
                ] {
                    let text = choice["delta"][field].as_str().filter(|t| !t.is_empty());
                    if let Some(text) = text {
                        if !say(kind, json!({"content": text})).await {
                            return;
                        }
                    }
                }
                if let Some(why) = choice["finish_reason"].as_str() {
                    finish = Some(why.to_string());
                }
            }
        }
        // Without one the old address closed early, and the new one says nothing more either
        let Some(why) = finish else { return };
        let written = match why.as_str() {
            "length" => most.unwrap(),
            _ => usage["completion_tokens"].as_u64().unwrap_or(1),
        };
        let stats = json!({"input_tokens": usage["prompt_tokens"].as_u64().unwrap_or(0),
            "total_output_tokens": written, "reasoning_output_tokens": 0,
            "tokens_per_second": 50.0, "time_to_first_token_seconds": 0.01});
        let result = json!({"model_instance_id": "x", "output": [], "stats": stats});
        say("chat.end", json!({"result": result})).await;
    });
    let events = futures::stream::unfold(rx, |mut rx| async { rx.recv().await.map(|e| (e, rx)) });
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(Body::from_stream(events))
        .unwrap()
}
