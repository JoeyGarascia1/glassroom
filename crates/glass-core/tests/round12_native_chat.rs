//! GLASSROOM against a pretend LM Studio that has `/api/v1/chat`, the way 0.4.32 was seen to answer:
//! - `chat.end` carries the output and statistics, and no reason for stopping
//! - `store` is true unless the request says otherwise, and only then is there a `response_id`
//! - with `previous_response_id` the model reads everything kept under that id, then `input`
//! - a `reasoning` value the model doesn't take is refused (HTTP 400)
//! - a text longer than the context ends the stream right after `chat.start`, without a word
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::provider::lmstudio::LmStudioProvider;
use glass_core::provider::{
    ChatMessageInput, ChatStreamRequest, InferenceProvider, Reasoning, StreamBlock,
};
use glass_core::runner::{CompletedRunOutput, StartTurnRequest, StartedTurn, estimate_tokens};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

const CONTEXT: u32 = 4096;
const MODELS: [&str; 11] = [
    "echo", "picky", "strict", "cut", "breaks", "crashes", "silent", "slow", "too-big",
    "old-fields", "stays-down",
];
/// Everything the documentation lists for a request
const FIELDS: [&str; 15] = [
    "model", "input", "system_prompt", "integrations", "stream", "temperature", "top_p", "top_k",
    "min_p", "repeat_penalty", "max_output_tokens", "reasoning", "context_length", "store",
    "previous_response_id",
];

/// Who said it, and what
type Said = (String, String);

#[derive(Default)]
struct Fake {
    loaded: Mutex<Vec<String>>,
    /// Requests as sent: to load, to `/api/v1/chat`, to `/v1/chat/completions`
    loads: Mutex<Vec<Value>>,
    native: Mutex<Vec<Value>>,
    compat: Mutex<Vec<Value>>,
    /// What LM Studio keeps on disk, by response id
    kept: Mutex<HashMap<String, Vec<Said>>>,
    /// What the model had in front of it, once per answer
    read: Mutex<Vec<String>>,
}

impl Fake {
    /// The text the model reads for this answer, and the number of the answer
    fn reads(&self, chat: &[Said]) -> usize {
        let text: String = chat.iter().map(|(who, what)| format!("{who}: {what}\n")).collect();
        let mut read = self.read.lock().unwrap();
        read.push(text);
        read.len()
    }

    fn last_read(&self) -> String {
        self.read.lock().unwrap().last().cloned().unwrap_or_default()
    }

    fn requests(&self) -> usize {
        self.native.lock().unwrap().len() + self.compat.lock().unwrap().len()
    }

    /// "crashes" takes its engine down on the first request only, and so does "stays-down", which
    /// can't be loaded again
    fn crash(&self, model: &str) -> bool {
        let first = matches!(model, "crashes" | "stays-down") && self.read.lock().unwrap().len() == 1;
        if first {
            self.loaded.lock().unwrap().retain(|l| l != model);
        }
        first
    }
}

fn refusal(status: StatusCode, message: &str) -> Response {
    let body = json!({"error": {"type": "invalid_request", "message": message}});
    (status, Json(body)).into_response()
}

fn too_long(chat: &[Said]) -> bool {
    chat.iter().map(|(_, what)| estimate_tokens(what)).sum::<u32>() > CONTEXT
}

/// Sends the events. With `open` the connection then stays open and silent, until the app hangs up.
fn stream(events: Vec<String>, open: bool) -> Response {
    let events = futures::stream::iter(events.into_iter().map(|e| Ok::<_, std::io::Error>(Bytes::from(e))));
    let body = if open {
        Body::from_stream(events.chain(futures::stream::pending()))
    } else {
        Body::from_stream(events)
    };
    ([("content-type", "text/event-stream")], body).into_response()
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let rows: Vec<Value> = MODELS
        .iter()
        .map(|id| {
            let instances: Vec<Value> =
                loaded.iter().filter(|l| l == id).map(|l| json!({"id": l, "config": {}})).collect();
            let reasoning = match *id {
                "picky" => json!({"allowed_options": ["low", "medium", "high"], "default": "medium"}),
                _ => Value::Null,
            };
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test",
                "quantization": {"name": "4bit"}, "size_bytes": 1_000_000, "params_string": "270M",
                "loaded_instances": instances, "max_context_length": 8192, "format": "mlx",
                "capabilities": {"reasoning": reasoning}})
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let id = b["model"].as_str().unwrap().to_string();
    let context = b["context_length"].clone();
    f.loads.lock().unwrap().push(b);
    let again = f.loads.lock().unwrap().iter().filter(|l| l["model"] == id.as_str()).count() > 1;
    if id == "too-big" || (id == "stays-down" && again) {
        return refusal(StatusCode::BAD_REQUEST, "insufficient system resources");
    }
    if id == "old-fields" && f.loads.lock().unwrap().last().unwrap()["flash_attention"] == true {
        return refusal(StatusCode::BAD_REQUEST, "Unrecognized key(s) in object: 'flash_attention'");
    }
    f.loaded.lock().unwrap().push(id.clone());
    Json(json!({"status": "loaded", "instance_id": id, "load_config": {"context_length": context}}))
        .into_response()
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap().to_string();
    f.loaded.lock().unwrap().retain(|l| *l != id);
    Json(json!({}))
}

/// `POST /api/v1/chat`
async fn native(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let model = b["model"].as_str().unwrap().to_string();
    let input = b["input"].as_str().unwrap().to_string();
    f.native.lock().unwrap().push(b.clone());
    if let Some(field) = b.as_object().unwrap().keys().find(|k| !FIELDS.contains(&k.as_str())) {
        return refusal(StatusCode::BAD_REQUEST, &format!("unrecognized key: {field}"));
    }
    if model == "slow" {
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    if model == "picky" && !b["reasoning"].is_null() {
        return refusal(StatusCode::BAD_REQUEST, "this model does not support this reasoning setting");
    }
    let mut chat = match b["previous_response_id"].as_str() {
        None => Vec::new(),
        Some(id) => match f.kept.lock().unwrap().get(id) {
            Some(chat) => chat.clone(),
            None => return refusal(StatusCode::BAD_REQUEST, "previous_response_id was not found"),
        },
    };
    if let Some(text) = b["system_prompt"].as_str() {
        if model == "strict" {
            let why = "Only user, assistant and tool roles are supported, got system.";
            return refusal(StatusCode::INTERNAL_SERVER_ERROR, why);
        }
        chat.insert(0, ("system".into(), text.into()));
    }
    let hold = input.contains("HOLD");
    chat.push(("user".into(), input));

    let event = |value: Value| format!("event: {}\ndata: {value}\n\n", value["type"].as_str().unwrap());
    let delta = |text: &str| event(json!({"type": "message.delta", "content": text}));
    let end = |text: &str, tokens: Value, id: Option<&str>| {
        let output = if text.is_empty() { json!([]) } else { json!([{"type": "message", "content": text}]) };
        let mut result = json!({"model_instance_id": model, "output": output, "stats": {
            "input_tokens": 10, "total_output_tokens": tokens, "reasoning_output_tokens": 0,
            "tokens_per_second": 50.0, "time_to_first_token_seconds": 0.1}});
        if let Some(id) = id {
            result["response_id"] = json!(id);
        }
        event(json!({"type": "chat.end", "result": result}))
    };
    let mut events = vec![
        event(json!({"type": "chat.start", "model_instance_id": model})),
        event(json!({"type": "prompt_processing.start"})),
        event(json!({"type": "prompt_processing.progress", "progress": 0.5})),
    ];
    if too_long(&chat) {
        events.truncate(1);
        return stream(events, false);
    }
    let answer = format!("answer {}", f.reads(&chat));
    events.push(event(json!({"type": "prompt_processing.end"})));
    if hold || model == "breaks" || f.crash(&model) {
        events.push(delta("Half an"));
        return stream(events, hold);
    }
    let (text, tokens) = match model.as_str() {
        // Stops exactly at the limit. The documentation has no field that says so
        "cut" => ("The first half of".to_string(), b["max_output_tokens"].clone()),
        "silent" => (String::new(), json!(0)),
        _ => (answer, json!(3)),
    };
    if !text.is_empty() {
        events.push(event(json!({"type": "message.start"})));
        events.push(delta(&text));
        events.push(event(json!({"type": "message.end"})));
    }
    let id = format!("resp_{}", uuid::Uuid::new_v4().simple());
    let stores = b["store"] != json!(false);
    events.push(end(&text, tokens, stores.then_some(id.as_str())));
    if stores {
        chat.push(("assistant".into(), text));
        f.kept.lock().unwrap().insert(id, chat);
    }
    stream(events, false)
}

/// `POST /v1/chat/completions`, which keeps nothing
async fn compat(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let model = b["model"].as_str().unwrap().to_string();
    f.compat.lock().unwrap().push(b.clone());
    if model == "slow" {
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    if model == "picky" && !b["reasoning_effort"].is_null() {
        return refusal(StatusCode::BAD_REQUEST, "unsupported reasoning_effort");
    }
    let text_of = |m: &Value, key: &str| m[key].as_str().unwrap().to_string();
    let chat: Vec<Said> = b["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (text_of(m, "role"), text_of(m, "content")))
        .collect();
    if too_long(&chat) {
        return refusal(StatusCode::BAD_REQUEST, "Context size has been exceeded.");
    }
    let answer = format!("answer {}", f.reads(&chat));
    let hold = chat.last().is_some_and(|(_, text)| text.contains("HOLD"));
    let delta = |text: &str| format!("data: {}\n\n", json!({"choices": [{"delta": {"content": text}}]}));
    if hold || model == "breaks" || f.crash(&model) {
        return stream(vec![delta("Half an")], hold);
    }
    let (text, finish) = match model.as_str() {
        "cut" => ("The first half of".to_string(), "length"),
        "silent" => (String::new(), "stop"),
        _ => (answer, "stop"),
    };
    let end = json!({"choices": [{"delta": {}, "finish_reason": finish}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 3}});
    stream(vec![delta(&text), format!("data: {end}\n\n"), "data: [DONE]\n\n".into()], false)
}

async fn serve() -> (Arc<Fake>, String) {
    let fake = Arc::new(Fake::default());
    let app = Router::new()
        .route("/api/v1/models", get(models))
        .route("/api/v1/models/load", post(load))
        .route("/api/v1/models/unload", post(unload))
        .route("/api/v1/chat", post(native))
        .route("/v1/chat/completions", post(compat))
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (fake, format!("http://{addr}"))
}

struct Rig {
    core: Arc<GlassCore>,
    fake: Arc<Fake>,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn ask(model: &str, origin: &str, prompt: &str) -> StartTurnRequest {
    StartTurnRequest {
        origin: origin.into(),
        model_id: model.into(),
        prompt: prompt.into(),
        ..Default::default()
    }
}

/// The next message in the same chat
fn then(before: &StartedTurn, model: &str, prompt: &str) -> StartTurnRequest {
    StartTurnRequest {
        chat_id: Some(before.chat.id.clone()),
        ..ask(model, "me", prompt)
    }
}

impl Rig {
    async fn new() -> Self {
        // These tests must never start or stop the LM Studio on this Mac
        static NO_LMS: Once = Once::new();
        NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });
        let (fake, url) = serve().await;
        let dir = std::env::temp_dir().join(format!("glassroom_r12_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = AppConfig {
            provider_mode: ProviderMode::Live,
            lm_studio_base_url: url,
            ..Default::default()
        };
        let p = cfg.profiles.get_mut("dev_m1_8gb").unwrap();
        p.max_concurrent_models = 8;
        p.max_concurrent_streams = 3;
        p.default_context_length = CONTEXT;
        p.auto_unload_on_switch = false;
        let core = GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap();
        Self { core, fake, dir }
    }

    async fn turn(&self, req: StartTurnRequest) -> (StartedTurn, CompletedRunOutput) {
        let (started, done) = self.core.start_chat_turn(req).await.unwrap();
        let out = tokio::time::timeout(Duration::from_secs(20), done).await.unwrap().unwrap();
        (started, out)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_sees_the_whole_chat() {
    let r = Rig::new().await;
    let (first, out) = r.turn(ask("echo", "me", "My cat is called Mitten.")).await;
    assert_eq!((out.status.as_str(), out.output_text.as_str()), ("completed", "answer 1"), "{:?}", out.error);
    assert!(!r.fake.native.lock().unwrap().is_empty(), "the native endpoint was not used");
    let (_, out) = r.turn(then(&first, "echo", "What is it called?")).await;
    assert_eq!(out.output_text, "answer 2", "{:?}", out.error);
    let read = r.fake.last_read();
    assert!(read.contains("Mitten") && read.contains("answer 1") && read.contains("What is it called?"), "{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_goes_on_although_lm_studio_kept_nothing() {
    let r = Rig::new().await;
    let (first, _) = r.turn(ask("echo", "me", "My cat is called Mitten.")).await;
    r.fake.kept.lock().unwrap().clear();
    let (_, out) = r.turn(then(&first, "echo", "What is it called?")).await;
    assert_eq!(out.status, "completed", "{:?}", out.error);
    assert!(r.fake.last_read().contains("Mitten"));
}

// ---- What comes back

/// ADR-030, ADR-031: a cut-off answer must say so. Agents get `truncated` from the same place.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_was_cut_off_says_so() {
    let r = Rig::new().await;
    let (job, out) = r.turn(ask("cut", "claude", "Summarise this.")).await;
    assert_eq!((out.status.as_str(), out.output_text.as_str()), ("completed", "The first half of"));
    let job = r.core.get_job_status(&job.job_id).await.unwrap();
    assert!(job.truncated, "the agent is told that this is the whole answer");
}

/// The stream ends without `chat.end`, which the documentation says always comes last.
#[tokio::test(flavor = "multi_thread")]
async fn half_an_answer_is_not_a_finished_one() {
    let r = Rig::new().await;
    let (_, out) = r.turn(ask("breaks", "me", "Tell me all.")).await;
    assert_eq!((out.status.as_str(), out.output_text.as_str()), ("failed", "Half an"));
}

/// ADR-037: an agent's job starts over when the engine went down under it.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_job_starts_over_after_a_crash() {
    let r = Rig::new().await;
    let (job, out) = r.turn(ask("crashes", "claude", "Tell me all.")).await;
    assert_eq!((out.status.as_str(), out.output_text.as_str()), ("completed", "answer 2"));
    assert!(r.core.get_job_status(&job.job_id).await.unwrap().started_over);
}

/// Then the first try is all there is, for the agent and in the chat.
#[tokio::test(flavor = "multi_thread")]
async fn what_an_agents_job_wrote_stays_if_the_model_does_not_come_back() {
    let r = Rig::new().await;
    let (job, out) = r.turn(ask("stays-down", "claude", "Tell me all.")).await;
    let (_, before) = r.turn(ask("breaks", "me", "Tell me all.")).await;
    assert_eq!((out.status.as_str(), out.output_text.as_str()), ("failed", before.output_text.as_str()));
    assert!(!out.output_text.is_empty() && out.error.is_some_and(|e| e.contains("could not be started again")));
    let chat = r.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
    let blocks: Vec<&str> = chat.messages[1].blocks.iter().map(|b| b.content.as_str()).collect();
    assert_eq!((blocks.len(), blocks[0]), (2, out.output_text.as_str()), "the text, then what went wrong");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_answer_at_all_is_a_failure() {
    let r = Rig::new().await;
    let (_, out) = r.turn(ask("silent", "claude", "Tell me all.")).await;
    assert_eq!(out.status, "failed", "an empty answer counts as done: {out:?}");
}

/// ADR-030: a thinking level the model doesn't take is left out, and the job runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_thinking_level_never_breaks_a_job() {
    let r = Rig::new().await;
    let mut req = ask("picky", "claude", "Summarise this.");
    req.reasoning = Some(Reasoning::Low);
    let (_, out) = r.turn(req).await;
    assert_eq!(out.status, "completed", "{:?}", out.error);
}

/// `system_prompt` becomes a system message, which some chat templates refuse (#2219).
#[tokio::test(flavor = "multi_thread")]
async fn a_model_without_a_system_role_still_does_jobs() {
    let r = Rig::new().await;
    let (_, out) = r.turn(ask("strict", "claude", "Summarise this.")).await;
    assert_eq!(out.status, "completed", "{:?}", out.error);
}

// ---- What the model reads in later turns

#[tokio::test(flavor = "multi_thread")]
async fn after_retry_the_model_does_not_see_the_old_answer() {
    let r = Rig::new().await;
    let (first, _) = r.turn(ask("echo", "me", "Name a colour.")).await;
    let mut retry = then(&first, "echo", "Name a colour.");
    retry.replaces = Some(first.user_message_id.clone());
    let (_, out) = r.turn(retry).await;
    assert_eq!(out.output_text, "answer 2", "{:?}", out.error);
    let read = r.fake.last_read();
    assert!(!read.contains("answer 1"), "the rejected answer is still in front of the model:\n{read}");
    assert_eq!(read.matches("Name a colour.").count(), 1, "asked twice:\n{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_you_take_out_with_edit_is_gone() {
    let r = Rig::new().await;
    let (first, _) = r.turn(ask("echo", "me", "The key is TOPSECRET42. Say hello.")).await;
    let mut edit = then(&first, "echo", "Say hello.");
    edit.replaces = Some(first.user_message_id.clone());
    r.turn(edit).await;
    let read = r.fake.last_read();
    assert!(!read.contains("TOPSECRET42"), "still sent to the model:\n{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_you_stopped_is_still_known_later() {
    let r = Rig::new().await;
    let (first, _) = r.turn(ask("echo", "me", "Hello.")).await;
    let stopped = then(&first, "echo", "HOLD on: the deadline is Friday. Write a long plan.");
    let (job, done) = r.core.start_chat_turn(stopped).await.unwrap();
    let mut phase = String::new();
    for _ in 0..200 {
        phase = r.core.get_job_status(&job.job_id).await.unwrap().phase;
        if phase == "streaming" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(phase, "streaming");
    assert!(r.core.cancel_run(&first.chat.id).await);
    assert_eq!(done.await.unwrap().status, "cancelled");

    let (_, out) = r.turn(then(&first, "echo", "Shorter please.")).await;
    assert_eq!(out.status, "completed", "{:?}", out.error);
    let read = r.fake.last_read();
    assert!(read.contains("the deadline is Friday"), "the model never saw the stopped question:\n{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_took_the_other_way_is_still_known() {
    let r = Rig::new().await;
    let (first, _) = r.turn(ask("picky", "me", "Hello.")).await;
    let mut second = then(&first, "picky", "The code word is PLUM.");
    second.reasoning = Some(Reasoning::Low);
    let (_, out) = r.turn(second).await;
    assert_eq!(out.status, "completed", "{:?}", out.error);
    r.turn(then(&first, "picky", "What is the code word?")).await;
    let read = r.fake.last_read();
    assert!(read.contains("PLUM"), "a whole turn is missing:\n{read}");
}

/// GLASSROOM leaves out the oldest messages. LM Studio must not read more than what it is sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_chat_goes_on() {
    let r = Rig::new().await;
    let about_900_tokens = "words ".repeat(630);
    let (first, _) = r.turn(ask("echo", "me", &about_900_tokens)).await;
    let mut failed = Vec::new();
    for n in 2..=8 {
        let (_, out) = r.turn(then(&first, "echo", &about_900_tokens)).await;
        if out.status != "completed" {
            failed.push((n, out.error.unwrap_or_default()));
        }
    }
    assert!(failed.is_empty(), "these of 8 messages failed: {failed:?}");
}

/// LM Studio can only reuse what it has read if the text begins the same way. The first message goes
/// over one address and the next ones over the other, so both have to put the instructions in the
/// same place. Otherwise the model reads every file of the chat again.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_begins_like_the_first_turn() {
    let r = Rig::new().await;
    let (first, _) = r.turn(ask("echo", "claude", "FILE CONTENTS. Summarise this.")).await;
    r.fake.kept.lock().unwrap().clear();
    r.turn(then(&first, "echo", "And in one line?")).await;
    let read = r.fake.read.lock().unwrap().clone();
    assert_eq!(read.len(), 2);
    assert!(read[1].starts_with(&read[0]), "first:\n{}\nthen:\n{}", read[0], read[1]);
}

// ---- What LM Studio is left with

#[tokio::test(flavor = "multi_thread")]
async fn nothing_of_a_deleted_chat_stays_in_lm_studio() {
    let r = Rig::new().await;
    let (first, _) = r.turn(ask("echo", "me", "The key is TOPSECRET42.")).await;
    r.core.delete_chat(&first.chat.id).await.unwrap();
    let kept = r.fake.kept.lock().unwrap().clone();
    assert!(kept.is_empty(), "LM Studio still has a copy: {kept:?}");
}

/// The second request follows the broken-off one at once, past the pause of two seconds that is there
/// because LM Studio's engine crashed in that case (#2594).
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_timed_out_is_not_sent_again() {
    let (fake, url) = serve().await;
    let short = Duration::from_millis(400);
    let provider = LmStudioProvider::with_timeouts(url, short, short);
    let hello = ChatMessageInput { role: "user".into(), content: "Hello.".into() };
    let req = ChatStreamRequest {
        chat_id: "c".into(),
        model_id: "slow".into(),
        messages: vec![hello],
        origin: "me".into(),
        ..Default::default()
    };
    let mut blocks = provider.stream_chat(req).await.unwrap();
    while blocks.recv().await.is_some() {}
    assert_eq!(fake.requests(), 1, "the whole prompt was sent more than once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_load_that_was_refused_is_not_tried_twice() {
    let (fake, url) = serve().await;
    let provider = LmStudioProvider::new(url);
    let mut progress = provider.load_model("too-big", CONTEXT).await.unwrap();
    while progress.recv().await.is_some() {}
    let loads = fake.loads.lock().unwrap().clone();
    assert_eq!(loads.len(), 1, "{loads:?}");
}

/// An older LM Studio may not know two of the fields. Only then is a second try worth it.
#[tokio::test(flavor = "multi_thread")]
async fn a_load_with_fields_lm_studio_does_not_know_is_tried_without_them() {
    let (fake, url) = serve().await;
    let provider = LmStudioProvider::new(url);
    let mut progress = provider.load_model("old-fields", CONTEXT).await.unwrap();
    let mut last = None;
    while let Some(update) = progress.recv().await {
        last = Some(update);
    }
    assert!(last.is_some_and(|u| u.done && !u.failed));
    let loads = fake.loads.lock().unwrap().clone();
    assert_eq!(loads.len(), 2, "{loads:?}");
    assert!(loads[1].get("flash_attention").is_none(), "{loads:?}");
}

/// The new address ends the stream without a word. The old one gave the reason.
#[tokio::test(flavor = "multi_thread")]
async fn a_text_that_is_too_long_fails_with_a_reason() {
    let (_, url) = serve().await;
    let provider = LmStudioProvider::new(url);
    let long = ChatMessageInput { role: "user".into(), content: "words ".repeat(5000) };
    let req = ChatStreamRequest {
        chat_id: "c".into(),
        model_id: "echo".into(),
        messages: vec![long],
        origin: "claude".into(),
        max_tokens: Some(256),
        ..Default::default()
    };
    let mut blocks = provider.stream_chat(req).await.unwrap();
    let mut why = None;
    while let Some(block) = blocks.recv().await {
        if let StreamBlock::Error(text) = block {
            why = Some(text);
        }
    }
    let why = why.expect("half an answer without an error");
    assert!(why.contains("longer than the model's context"), "{why}");
}
