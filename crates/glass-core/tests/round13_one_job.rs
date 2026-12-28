//! Models like Qwen 3.5 to 3.8 leave far more memory behind when two jobs run on them at once, so
//! they take one at a time (ADR-048). What kind a model is stands in its `config.json`. This test
//! has a process of its own, because it moves the home folder where LM Studio keeps them.
mod common;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::runner::StartTurnRequest;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;

struct Fake {
    loads: Mutex<Vec<Value>>,
    /// Texts in the order in which LM Studio got them
    asked: Mutex<Vec<String>>,
    /// An answer ends for every permit
    end: Semaphore,
}

const SIZE: usize = 1_000_000;

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loads = f.loads.lock().unwrap();
    let rows: Vec<Value> = ["next", "plain"]
        .iter()
        .map(|id| {
            let loaded: Vec<Value> = loads
                .iter()
                .filter(|l| l["model"] == *id)
                .map(|l| json!({"id": id, "config": {"context_length": l["context_length"], "parallel": l["parallel"]}}))
                .collect();
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test", "size_bytes": SIZE,
                "params_string": "270M", "format": "mlx", "max_context_length": 8192, "loaded_instances": loaded,
                "capabilities": {"reasoning": {"allowed_options": ["low", "high"], "default": "high"}}})
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    f.loads.lock().unwrap().push(b.clone());
    Json(json!({"status": "loaded", "instance_id": b["model"]}))
}

async fn chat(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let text = b["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
    // An agent's task comes behind the instructions
    f.asked.lock().unwrap().push(text.lines().last().unwrap().to_string());
    f.end.acquire().await.unwrap().forget();
    let sse = json!({"choices": [{"delta": {"reasoning_content": "Easy.", "content": "ok"}, "finish_reason": "stop"}]});
    ([("content-type", "text/event-stream")], format!("data: {sse}\n\ndata: [DONE]\n\n")).into_response()
}

#[tokio::test(flavor = "multi_thread")]
async fn such_a_model_takes_one_job_at_a_time() {
    let home = std::env::temp_dir().join(format!("glassroom_r13_{}", uuid::Uuid::new_v4()));
    for (model, layers) in [("next", json!(4)), ("plain", Value::Null)] {
        let folder = home.join(".lmstudio/models/test").join(model);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("model.safetensors"), vec![0; SIZE]).unwrap();
        // Every fourth layer keeps the context, the others a state. Without that all of them do
        let config = json!({"head_dim": 256, "num_attention_heads": 16, "num_hidden_layers": 48,
            "num_key_value_heads": 2, "full_attention_interval": layers});
        std::fs::write(folder.join("config.json"), config.to_string()).unwrap();
    }
    unsafe { std::env::set_var("HOME", &home) };

    let fake = Arc::new(Fake { loads: Mutex::default(), asked: Mutex::default(), end: Semaphore::new(0) });
    let app = Router::new()
        .route("/api/v1/models", get(models))
        .route("/api/v1/models/load", post(load))
        .route("/v1/chat/completions", post(chat))
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });
    let mut cfg = AppConfig {
        provider_mode: ProviderMode::Live,
        lm_studio_base_url: format!("http://{addr}"),
        ..Default::default()
    };
    let p = cfg.profiles.get_mut("dev_m1_8gb").unwrap();
    (p.max_concurrent_models, p.max_concurrent_streams, p.default_context_length) = (2, 3, 4096);
    p.auto_unload_on_switch = false;
    let core = GlassCore::with_paths(cfg, &home.join("g.db")).await.unwrap();
    // The list says what kind they are
    let kinds: Vec<_> = core.list_models().await.unwrap().iter().map(|m| (m.one_job, m.parallel_jobs)).collect();
    assert_eq!(kinds, [(true, 1), (false, 3)]);

    let ask = async |origin: &str, model: &str, text: &str| {
        let req = StartTurnRequest {
            origin: origin.into(),
            model_id: model.into(),
            prompt: text.into(),
            ..Default::default()
        };
        let started = core.start_chat_turn(req).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        started
    };
    let asked = || fake.asked.lock().unwrap().clone();
    let (_, first) = ask("claude", "next", "first").await;
    let (second_job, second) = ask("codex", "next", "second").await;
    let (_, mine) = ask("me", "next", "mine").await;
    let (_, beside) = ask("claude", "plain", "beside").await;
    assert_eq!(asked(), ["first", "beside"], "another model goes on");
    assert_eq!(core.get_job_status(&second_job.job_id).await.unwrap().phase, "queued");

    for (ends, then) in [(first, "mine"), (beside, "mine"), (mine, "second")] {
        fake.end.add_permits(1);
        assert_eq!(ends.await.unwrap().status, "completed");
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(asked().last().unwrap(), then, "the person goes first");
    }
    fake.end.add_permits(1);
    assert_eq!(second.await.unwrap().status, "completed");

    let loads = fake.loads.lock().unwrap().clone();
    let of = |model: &str| loads.iter().find(|l| l["model"] == model).unwrap()["parallel"].clone();
    assert_eq!((of("next"), of("plain")), (json!(1), Value::Null), "LM Studio is told, too");

    // The test set counts as the user, so agents who came earlier wait as well
    core.import_tests("{\"task\":\"the test\"}").await.unwrap();
    let (_, runs) = ask("claude", "next", "agent 1").await;
    let (_, waits) = ask("claude", "next", "agent 2").await;
    core.run_tests("next", None, None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.end.add_permits(3);
    for job in [runs, waits] {
        assert_eq!(job.await.unwrap().status, "completed");
    }
    assert_eq!(asked()[4..], ["agent 1", "the test", "agent 2"]);
    // Its answer remembers which version gave it, what that thought, and how much it was set to
    let run = core.db.list_tests().await.unwrap().remove(0).runs.remove(0);
    let version = core.list_models().await.unwrap().iter().find(|m| m.id == "next").unwrap().weights.clone();
    assert!(version.is_some());
    assert_eq!(run.weights, version);
    assert_eq!((run.thinking.as_deref(), run.thinking_level.as_deref(), run.reasoning), (Some("Easy."), Some("high"), None));
    let answer = core.db.get_chat_detail(&second_job.chat.id).await.unwrap().unwrap().messages.remove(1);
    core.save_test(&answer.id).await.unwrap();
    let saved = core.db.list_tests().await.unwrap().into_iter().find(|c| c.id == answer.id).unwrap();
    assert_eq!(saved.thinking_level.as_deref(), Some("high"), "nobody asked for one, and it is known all the same");

    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&home);
}
