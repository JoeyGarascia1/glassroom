//! Engines that crash, requests that come
//! too soon after a Stop, and models that come and go.
mod common;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::db::test_set::{Mark, TestRun};
use glass_core::events::AppEvent;
use glass_core::files::AttachedFile;
use glass_core::provider::Reasoning;
use glass_core::roles::{ModelRole, RoleModel};
use glass_core::runner::admission::MemoryState;
use glass_core::runner::{CancelledBy, StartTurnRequest};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

const MODELS: [&str; 9] =
    ["fragile", "hopeless", "flaky", "held", "echo", "thinker", "shaky", "levels", "switch"];

#[derive(Default)]
struct Fake {
    installed: Mutex<Vec<String>>,
    loaded: Mutex<Vec<String>>,
    loads: Mutex<Vec<String>>,
    chats: Mutex<Vec<(Instant, Value)>>,
    /// Models that break off every answer but stay loaded
    failing: Mutex<Vec<String>>,
    /// When a "held" answer lost its reader
    closed: Mutex<Vec<Instant>>,
}

impl Fake {
    fn requests(&self, model: &str) -> usize {
        let chats = self.chats.lock().unwrap();
        chats.iter().filter(|(_, b)| b["model"] == model).count()
    }
}

struct Open(Arc<Fake>);
impl Drop for Open {
    fn drop(&mut self) {
        self.0.closed.lock().unwrap().push(Instant::now());
    }
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let installed = f.installed.lock().unwrap().clone();
    let rows: Vec<Value> = installed
        .iter()
        .map(|id| {
            let instances: Vec<Value> =
                loaded.iter().filter(|l| *l == id).map(|l| json!({"id": l, "config": {}})).collect();
            let reasoning = match id.as_str() {
                "thinker" => json!({"allowed_options": ["low", "high"], "default": "high"}),
                "levels" => json!({"allowed_options": ["off", "low", "high"], "default": "high"}),
                "switch" => json!({"allowed_options": ["off", "on"], "default": "on"}),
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

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap().to_string();
    f.loads.lock().unwrap().push(id.clone());
    f.loaded.lock().unwrap().push(id.clone());
    Json(json!({"status": "loaded", "instance_id": id}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap();
    f.loaded.lock().unwrap().retain(|l| l != id);
    Json(json!({}))
}

fn event(value: Value) -> Result<Bytes, std::io::Error> {
    Ok(Bytes::from(format!("data: {value}\n\n")))
}

async fn chat(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let model = b["model"].as_str().unwrap().to_string();
    f.chats.lock().unwrap().push((Instant::now(), b));
    let breaks_off_after = |ms: u64| {
        let piece = event(json!({"choices": [{"delta": {"content": "Half an"}}]}));
        // Time for the first piece to leave before the connection goes
        let broken = futures::stream::once(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            Err(std::io::Error::other("the engine crashed"))
        });
        Body::from_stream(futures::stream::iter([piece]).chain(broken)).into_response()
    };
    let half_an_answer = || breaks_off_after(100);
    let crash = |f: &Fake| {
        f.loaded.lock().unwrap().retain(|l| *l != model);
        half_an_answer()
    };
    if f.failing.lock().unwrap().contains(&model) {
        return half_an_answer();
    }
    match model.as_str() {
        // The engine takes every job down with it, and runs well after that. The third job hears of
        // it only when another has loaded the model again
        "shaky" if f.loads.lock().unwrap().iter().filter(|l| *l == "shaky").count() == 1 => {
            let last = f.requests("shaky") == 3;
            while f.requests("shaky") < 3 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            f.loaded.lock().unwrap().retain(|l| *l != model);
            breaks_off_after(if last { 1500 } else { 100 })
        }
        "fragile" if f.requests("fragile") == 1 => crash(&f),
        "hopeless" => crash(&f),
        // Breaks off too, but the model is still there
        "flaky" => half_an_answer(),
        "held" => {
            let open = Open(Arc::clone(&f));
            let drip = futures::stream::unfold(open, |open| async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                Some((event(json!({"choices": [{"delta": {"content": "."}}]})), open))
            });
            Body::from_stream(drip).into_response()
        }
        _ => {
            let end = event(json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}));
            let done = Ok(Bytes::from("data: [DONE]\n\n"));
            Body::from_stream(futures::stream::iter([end, done])).into_response()
        }
    }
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

fn ask(model: &str, origin: &str) -> StartTurnRequest {
    StartTurnRequest {
        model_id: model.into(),
        origin: origin.into(),
        prompt: "Go".into(),
        ..Default::default()
    }
}

impl Rig {
    async fn new() -> Self {
        // These tests must never start or stop the LM Studio on this Mac
        static NO_LMS: Once = Once::new();
        NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });
        let fake = Arc::new(Fake::default());
        *fake.installed.lock().unwrap() = MODELS.map(ToString::to_string).to_vec();
        let app = Router::new()
            .route("/api/v1/models", get(models))
            .route("/api/v1/models/load", post(load))
            .route("/api/v1/models/unload", post(unload))
            .route("/v1/chat/completions", post(chat))
            .with_state(Arc::clone(&fake));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("glassroom_r7_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = AppConfig {
            provider_mode: ProviderMode::Live,
            lm_studio_base_url: format!("http://{addr}"),
            ..Default::default()
        };
        for p in cfg.profiles.values_mut() {
            p.max_concurrent_models = 8;
            p.max_concurrent_streams = 4;
            p.default_context_length = 4096;
        }
        let core = GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap();
        Self { core, fake, dir }
    }

    /// Runs one job and returns its status, output and error.
    async fn run(&self, model: &str, origin: &str) -> (String, String, String) {
        let (job, done) = self.core.start_chat_turn(ask(model, origin)).await.unwrap();
        let out = done.await.unwrap();
        // What the window reads back is what the agent got
        let chat = self.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
        let answer = chat.messages.last().unwrap();
        let saved: String = answer.blocks.iter().map(|b| b.content.as_str()).collect();
        assert!(saved.starts_with(&out.output_text), "{saved}");
        assert_eq!(chat.chat.status, out.status);
        (out.status, out.output_text, out.error.unwrap_or_default())
    }
}

/// Step 4: a job of an agent survives one crash of the engine, and only one.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_job_outlives_a_crash_of_the_engine() {
    let r = Rig::new().await;
    let started = Instant::now();
    let (status, output, _) = r.run("fragile", "claude").await;
    assert_eq!((status.as_str(), output.as_str()), ("completed", "ok"), "nothing of the first try is left");
    assert_eq!(r.fake.requests("fragile"), 2);
    assert_eq!(*r.fake.loads.lock().unwrap(), ["fragile", "fragile"], "it had to be loaded again");
    assert!(started.elapsed() < Duration::from_secs(5));

    let (status, output, error) = r.run("hopeless", "claude").await;
    assert_eq!((status.as_str(), output.as_str()), ("failed", "Half an"));
    assert!(error.contains("broke off"), "{error}");
    assert_eq!(r.fake.requests("hopeless"), 2, "never a third time");

    // The model is still loaded, so this was no crash
    assert_eq!(r.run("flaky", "claude").await.0, "failed");
    assert_eq!(r.fake.requests("flaky"), 1);

    // Three at once, as on a 128 GB Mac: one crash ends them all, and all of them come back
    let jobs = futures::future::join_all((0..3).map(|_| r.run("shaky", "claude"))).await;
    assert!(jobs.iter().all(|(status, output, _)| status == "completed" && output == "ok"), "{jobs:?}");
    assert_eq!(r.fake.requests("shaky"), 6);
    let loads = r.fake.loads.lock().unwrap().iter().filter(|l| *l == "shaky").count();
    assert_eq!(loads, 2, "loaded again once, not once per job");

    // The person sees what happened and has the Retry button
    let (status, output, _) = r.run("hopeless", "me").await;
    assert_eq!((status.as_str(), output.as_str()), ("failed", "Half an"));
    assert_eq!(r.fake.requests("hopeless"), 3);
}

/// Unloading is no crash: what ran on the model stops, and nothing loads it again.
#[tokio::test(flavor = "multi_thread")]
async fn unloading_a_model_stops_what_runs_on_it() {
    let r = Rig::new().await;
    let (job, done) = r.core.start_chat_turn(ask("held", "claude")).await.unwrap();
    while r.core.get_job_status(&job.job_id).await.unwrap().phase != "streaming" {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    r.core.unload_for_user("held").await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(5), done).await.unwrap().unwrap();
    assert_eq!(out.status, "cancelled");
    let job = r.core.get_job_status(&job.job_id).await.unwrap();
    assert_eq!((job.cancelled_by.as_deref(), job.started_over), (Some("user"), false));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(*r.fake.loads.lock().unwrap(), ["held"], "not loaded again");
    assert!(r.fake.loaded.lock().unwrap().is_empty());
}

/// A new name shows everywhere at once, outlives the job that runs and moves no chat in the list.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_can_be_renamed_while_it_runs() {
    let r = Rig::new().await;
    let (older, _done) = r.core.start_chat_turn(ask("held", "me")).await.unwrap();
    while r.core.get_job_status(&older.job_id).await.unwrap().phase != "streaming" {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let newer = r.core.db.create_chat("newer", "Newer", "me", None, None, "held", "completed").await;
    assert_eq!(newer.unwrap().title, "Newer");
    let id = older.chat.id.as_str();
    let mut events = r.core.events.subscribe();
    r.core.rename_chat(id, "  Budget\n for   May ").await.unwrap();
    // News about how far the answer is can still be on its way, with the old name
    let told = loop {
        if let AppEvent::ChatUpdated(c) = events.recv().await.unwrap()
            && c.title != "Go"
        {
            break c;
        }
    };
    assert_eq!((told.title.as_str(), told.status.as_str()), ("Budget for May", "streaming"));
    assert_eq!(r.core.get_active_runs().await[0].title, "Budget for May");
    let list = r.core.db.list_chats().await.unwrap();
    assert_eq!(list[0].title, "Newer", "the renamed chat keeps its place");

    r.core.cancel_run(id).await;
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let AppEvent::ChatUpdated(c) = events.recv().await.unwrap()
                && c.status == "cancelled"
            {
                return c.title;
            }
        }
    });
    assert_eq!(ended.await.unwrap(), "Budget for May", "the end of the job brings no old name back");
    assert_eq!(r.core.search_chats("budget for").await.unwrap().len(), 1);

    assert!(r.core.rename_chat(id, " \n ").await.is_err(), "no empty names");
    assert!(r.core.rename_chat("gone", "x").await.is_err());
    r.core.rename_chat(id, &"ü".repeat(500)).await.unwrap();
    let kept = r.core.db.get_chat(id).await.unwrap().unwrap().title;
    assert_eq!(kept.chars().count(), 120);
}

/// Step 4: LM Studio gets a moment to end a stopped answer before the same model hears the next.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_request_waits_a_moment_after_a_stop() {
    let r = Rig::new().await;
    let (other, _other_done) = r.core.start_chat_turn(ask("held", "claude")).await.unwrap();
    let (job, done) = r.core.start_chat_turn(ask("held", "me")).await.unwrap();
    for id in [&other.job_id, &job.job_id] {
        while r.core.get_job_status(id).await.unwrap().phase != "streaming" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    assert!(r.core.cancel_run_by(&job.job_id, CancelledBy::User).await);
    assert_eq!(done.await.unwrap().status, "cancelled", "stopping itself takes no time");
    let mut next = ask("held", "me");
    next.chat_id = Some(job.chat.id.clone());
    let (next, _done) = r.core.start_chat_turn(next).await.expect("the chat is free at once");

    // Another model has nothing to do with it
    let before = Instant::now();
    assert_eq!(r.run("echo", "me").await.0, "completed");
    assert!(before.elapsed() < Duration::from_secs(1));

    // Another answer is stopped during the pause, so the pause counts from there
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(r.core.cancel_run(&other.job_id).await);

    while r.fake.requests("held") < 3 {
        assert!(before.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let second = r.fake.chats.lock().unwrap().iter().rfind(|(_, b)| b["model"] == "held").unwrap().0;
    let closed = r.fake.closed.lock().unwrap()[1];
    let pause = second - closed;
    assert!((1.8..3.0).contains(&pause.as_secs_f64()), "{pause:?}");
    r.core.cancel_run(&next.job_id).await;
}

/// Step 4: a model that the user loaded again in LM Studio is theirs, not GLASSROOM's.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_loaded_again_elsewhere_is_not_ours_any_more() {
    let r = Rig::new().await;
    assert_eq!(r.run("echo", "me").await.0, "completed");
    r.fake.loaded.lock().unwrap().clear();
    r.core.forget_unloaded(&r.core.list_models().await.unwrap()).await;
    r.fake.loaded.lock().unwrap().push("echo".into());
    r.core.shutdown().await;
    assert_eq!(*r.fake.loaded.lock().unwrap(), ["echo"], "quitting left it alone");
}

/// Steps 6 and 7: a role leads to its model, and a missing one is named, never swapped silently.
#[tokio::test(flavor = "multi_thread")]
async fn roles_lead_to_their_model_and_say_when_it_is_gone() {
    let r = Rig::new().await;
    let pick = async |requested: Option<&str>, chat: Option<&str>| {
        let picked = r.core.resolve_model(requested, chat).await;
        picked.map(|p| (p.model.id, p.reasoning, p.note.unwrap_or_default())).map_err(|e| e.to_string())
    };
    let set = async |main: ModelRole, bulk: ModelRole| {
        let mut cfg = r.core.config.read().await.clone();
        (cfg.main_model, cfg.bulk_model) = (main, bulk);
        r.core.update_config(cfg).await.unwrap()
    };
    let none = ModelRole::default;

    let err = pick(None, None).await.unwrap_err();
    assert!(err.contains("has set no main model") && err.contains("fragile, hopeless"), "{err}");
    let mut quick = ModelRole::of("thinker");
    quick.now.as_mut().unwrap().reasoning = Some(Reasoning::High);
    set(ModelRole::of("echo"), quick).await;
    assert_eq!(pick(None, None).await.unwrap(), ("echo".into(), None, "".into()));
    assert_eq!(pick(Some("Bulk"), None).await.unwrap(), ("thinker".into(), Some(Reasoning::High), "".into()));
    // The level goes with the model, and the chat's own model goes before the main one
    assert_eq!(pick(None, Some("thinker")).await.unwrap().1, Some(Reasoning::High));
    assert_eq!(pick(Some("bulk"), Some("held")).await.unwrap().0, "thinker");

    // Nobody chose a level: a little for bulk work, or none if there is only a switch
    let level = async |main: &str, bulk: &str, asked: Option<&str>| {
        set(ModelRole::of(main), ModelRole::of(bulk)).await;
        pick(asked, None).await.unwrap().1
    };
    assert_eq!(level("echo", "levels", Some("bulk")).await, Some(Reasoning::Low));
    assert_eq!(level("echo", "levels", Some("levels")).await, Some(Reasoning::Low));
    assert_eq!(level("echo", "switch", Some("bulk")).await, Some(Reasoning::Off));
    assert_eq!(level("echo", "echo", Some("bulk")).await, None);
    assert_eq!(level("levels", "echo", None).await, None, "the main model decides for itself");
    assert_eq!(level("levels", "levels", None).await, None);
    assert_eq!(level("levels", "levels", Some("bulk")).await, Some(Reasoning::Low));
    let mut chosen = ModelRole::of("levels");
    chosen.now.as_mut().unwrap().reasoning = Some(Reasoning::High);
    set(ModelRole::of("echo"), chosen).await;
    assert_eq!(pick(Some("bulk"), None).await.unwrap().1, Some(Reasoning::High));
    set(ModelRole::of("echo"), ModelRole::of("thinker")).await;

    // Going back takes one step, in both directions
    let cfg = set(ModelRole::of("flaky"), none()).await;
    let before = |role: &ModelRole| role.before.as_ref().map(|m| m.model.clone()).unwrap_or_default();
    assert_eq!((before(&cfg.main_model), before(&cfg.bulk_model)), ("echo".into(), "thinker".into()));
    let back = ModelRole { now: cfg.main_model.before.clone(), ..cfg.main_model };
    let cfg = set(back, none()).await;
    assert_eq!(before(&cfg.main_model), "flaky");
    let same = set(cfg.main_model.clone(), none()).await;
    assert_eq!(before(&same.main_model), "flaky", "saving something else changes nothing here");

    // No bulk model: the main one, and the agent is told. This one can't stop thinking
    set(ModelRole::of("thinker"), none()).await;
    let (id, level, note) = pick(Some("bulk"), None).await.unwrap();
    assert_eq!((id.as_str(), level), ("thinker", Some(Reasoning::Low)));
    assert!(note.contains("no bulk model") && note.contains("ran on thinker"), "{note}");

    // The main model was deleted
    r.fake.installed.lock().unwrap().retain(|m| m != "thinker");
    let err = pick(None, None).await.unwrap_err();
    assert!(err.contains("main model thinker isn't installed any more"), "{err}");
    r.fake.loaded.lock().unwrap().push("held".into());
    let (id, _, note) = pick(None, Some("gone")).await.unwrap();
    assert_eq!(id, "held");
    assert!(note.contains("chat's model gone") && note.contains("main model thinker"), "{note}");
    assert!(pick(Some("thinker"), None).await.unwrap_err().contains("`thinker` is not installed"));

    // What a job says about it survives a restart
    let mut req = ask("echo", "claude");
    req.model_note = Some(note.clone());
    let (job, done) = r.core.start_chat_turn(req).await.unwrap();
    done.await.unwrap();
    assert_eq!(r.core.get_job_status(&job.job_id).await.unwrap().model_note.as_ref(), Some(&note));
    let detail = r.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
    assert!(detail.messages[0].blocks[0].metadata_json.contains("chat's model gone"));
}

/// Step 7: a settings file from before the roles keeps its default model, once.
#[test]
fn the_old_default_model_becomes_the_main_model() {
    let dir = std::env::temp_dir().join(format!("glassroom_r7_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    let mut old = serde_json::to_value(AppConfig::default()).unwrap();
    old["settings_version"] = json!(1);
    old["voice_announce_orchestrator"] = json!(true);
    old["default_delegate_model"] = json!("gamma");
    old["profiles"]["prod_m5max_128gb"]["max_concurrent_streams"] = json!(4);
    old["profiles"]["dev_m1_8gb"]["max_concurrent_streams"] = json!(4);
    std::fs::write(&path, old.to_string()).unwrap();
    let cfg = AppConfig::load_or_create_at(&path).unwrap();
    assert_eq!(cfg.main_model, ModelRole::of("gamma"));
    assert!(cfg.voice_announce_orchestrator, "chosen after version 1");
    let at_once = |name: &str| cfg.profiles[name].max_concurrent_streams;
    assert_eq!((at_once("prod_m5max_128gb"), at_once("dev_m1_8gb")), (3, 4));

    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    // The version before knows only this name. It drops the roles when it saves, and coming back
    // from it keeps at least the main model
    assert_eq!(saved["default_delegate_model"], json!("gamma"));
    let mut older = saved.clone();
    older.as_object_mut().unwrap().retain(|key, _| key != "main_model" && key != "bulk_model");
    std::fs::write(&path, older.to_string()).unwrap();
    assert_eq!(AppConfig::load_or_create_at(&path).unwrap().main_model, ModelRole::of("gamma"));
    let mut four = cfg.clone();
    four.profiles.get_mut("prod_m5max_128gb").unwrap().max_concurrent_streams = 4;
    four.main_model.now = Some(RoleModel { model: " ".into(), reasoning: None, context_length: None });
    four.sanitize();
    four.save_to(&path).unwrap();
    let again = AppConfig::load_or_create_at(&path).unwrap();
    assert_eq!(again.profiles["prod_m5max_128gb"].max_concurrent_streams, 4, "the user's choice");
    assert_eq!(again.main_model.now, None);
    let _ = std::fs::remove_dir_all(dir);
}

/// Step 8: a marked job is kept on its own, runs again on another model and can be exported.
#[tokio::test(flavor = "multi_thread")]
async fn a_marked_job_becomes_a_test_for_other_models() {
    let r = Rig::new().await;
    let mut req = ask("echo", "claude");
    req.files = vec![AttachedFile {
        path: "/tmp/build.log".into(),
        lines: Some((3, 9)),
        text: "error 17".into(),
        tokens: 4,
        part_of: None,
    }];
    let (job, done) = r.core.start_chat_turn(req).await.unwrap();
    done.await.unwrap();
    let chat = r.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
    let answer = chat.messages[1].id.clone();
    r.core.db.mark_answer(&answer, Some(Mark::Right)).await.unwrap();
    r.core.save_test(&answer).await.unwrap();
    assert!(r.core.save_test(&answer).await.unwrap_err().to_string().contains("already"));

    // A later answer depends on the chat before it, and a failed one is no example
    let mut later = ask("echo", "me");
    later.chat_id = Some(job.chat.id.clone());
    let (_, done) = r.core.start_chat_turn(later).await.unwrap();
    done.await.unwrap();
    let chat = r.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
    assert_eq!(chat.messages[1].mark.as_deref(), Some("right"));
    let err = r.core.save_test(&chat.messages[3].id).await.unwrap_err().to_string();
    assert!(err.contains("Only the first answer"), "{err}");
    let (failed, done) = r.core.start_chat_turn(ask("flaky", "me")).await.unwrap();
    done.await.unwrap();
    let failed = r.core.get_chat_detail(&failed.chat.id).await.unwrap().unwrap();
    assert!(r.core.save_test(&failed.messages[1].id).await.is_err());

    // It outlives its chat
    r.core.delete_chat(&job.chat.id).await.unwrap();
    let case = r.core.db.list_tests().await.unwrap().remove(0);
    assert_eq!((case.task.as_str(), case.expected.as_deref()), ("Go", Some("ok")));
    assert_eq!((case.origin.as_str(), case.files[0].text.as_str()), ("claude", "error 17"));
    // The window gets only their names, and the text when the user opens one
    let shown = serde_json::to_value(&case).unwrap();
    assert!(!shown.to_string().contains("error 17") && shown["file_labels"][0] == "/tmp/build.log (lines 3-9)", "{shown}");
    let files = r.core.db.test_files(&case.id).await.unwrap();
    assert_eq!((files.len(), files[0].text.as_str(), files[0].lines), (1, "error 17", Some((3, 9))));

    let finished = async || {
        let begun = Instant::now();
        while r.core.tests_running().await.is_some() {
            assert!(begun.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        r.core.db.list_tests().await.unwrap().remove(0).runs
    };
    let chats = r.core.list_chats().await.unwrap().len();
    r.core.run_tests("thinker", None, None).await.unwrap();
    assert!(r.core.run_tests("echo", None, None).await.is_err(), "one run at a time");
    let runs = finished().await;
    assert_eq!((runs.len(), runs[0].model_id.as_str(), runs[0].mark), (1, "thinker", Some(Mark::Right)));
    assert_eq!(runs[0].reasoning.as_deref(), Some("low"), "as an agent's job would run");
    assert_eq!(r.core.list_chats().await.unwrap().len(), chats, "its chat is gone again");
    // The model got exactly what it got the first time
    let sent = |model: &str| {
        let all = r.fake.chats.lock().unwrap();
        all.iter().find(|(_, b)| b["model"] == model).unwrap().1["messages"].clone()
    };
    assert_eq!(sent("thinker"), sent("echo"));
    assert!(sent("echo").to_string().contains("error 17"));

    // Once more takes the place of the first time. Another right answer is for the user to judge
    r.core.db.set_expected(&case.id, Some("something else")).await.unwrap();
    r.core.run_tests("thinker", Some(case.id.clone()), None).await.unwrap();
    let runs = finished().await;
    assert_eq!((runs.len(), runs[0].mark), (1, None));
    r.core.db.mark_test_run(&runs[0].id, Some(Mark::Wrong)).await.unwrap();

    // Stopping keeps nothing of the job that was running
    r.core.run_tests("held", None, None).await.unwrap();
    while r.fake.requests("held") == 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    r.core.stop_tests().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(finished().await.len(), 1);
    assert_eq!(r.core.list_chats().await.unwrap().len(), chats);

    let (one, two) = (r.core.export_tests(&r.dir).await.unwrap(), r.core.export_tests(&r.dir).await.unwrap());
    assert_ne!(one, two, "never over an earlier export");
    let row: Value = serde_json::from_str(std::fs::read_to_string(&one).unwrap().trim()).unwrap();
    assert_eq!((&row["task_written_by"], &row["task"]), (&json!("claude"), &json!("Go")));
    assert_eq!(row["files"][0], json!({"name": "/tmp/build.log (lines 3-9)", "text": "error 17"}));
    assert_eq!((&row["right_answer"], &row["runs"][0]["mark"]), (&json!("something else"), &json!("wrong")));

    r.core.db.delete_test(&case.id).await.unwrap();
    assert!(r.core.db.list_tests().await.unwrap().is_empty());
    assert!(r.core.export_tests(&r.dir).await.is_err());
}

/// A test run that goes wrong says so, and costs neither answers nor marks.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_test_run_costs_nothing() {
    let r = Rig::new().await;
    let mut events = r.core.events.subscribe();
    let mut notices = move || {
        let mut all = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let AppEvent::Notice { message, lasting: true, .. } = event {
                all.push(message);
            }
        }
        all
    };
    let db = &r.core.db;
    // Two of the user's own questions, one of them with a level of thinking
    let mut answers = Vec::new();
    for reasoning in [None, Some(Reasoning::High)] {
        let (job, done) =
            r.core.start_chat_turn(StartTurnRequest { reasoning, ..ask("echo", "me") }).await.unwrap();
        done.await.unwrap();
        let chat = r.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
        answers.push(chat.messages[1].id.clone());
        r.core.save_test(&chat.messages[1].id).await.unwrap();
    }
    let run = async |model: &str| {
        r.core.run_tests(model, None, None).await.unwrap();
        let begun = Instant::now();
        while r.core.tests_running().await.is_some() {
            assert!(begun.elapsed() < Duration::from_secs(15));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut cases = db.list_tests().await.unwrap();
        cases.reverse();
        cases.into_iter().map(|c| c.runs).collect::<Vec<Vec<TestRun>>>()
    };

    // Each is sent with the thinking its question asked for, and nothing else is added
    let runs = run("thinker").await;
    let effort: Vec<Value> = {
        let chats = r.fake.chats.lock().unwrap();
        let sent = chats.iter().filter(|(_, b)| b["model"] == "thinker");
        sent.map(|(_, b)| b["reasoning_effort"].clone()).collect()
    };
    assert_eq!(effort, [Value::Null, json!("high")]);
    assert_eq!((runs[0][0].reasoning.as_deref(), runs[1][0].reasoning.as_deref()), (None, Some("high")));
    assert_eq!(runs[0][0].mark, None, "for the user to judge");
    db.mark_test_run(&runs[0][0].id, Some(Mark::Wrong)).await.unwrap();

    // The same words again keep the user's mark
    assert_eq!(run("thinker").await[0][0].mark, Some(Mark::Wrong));
    assert!(notices().is_empty());

    // It fails now, but stays loaded: the old answers stay, and the user is told
    r.fake.failing.lock().unwrap().push("thinker".into());
    let runs = run("thinker").await;
    assert_eq!((runs[0].len(), runs[0][0].answer.as_str(), runs[0][0].mark), (1, "ok", Some(Mark::Wrong)));
    let told = notices();
    assert!(told.len() == 1 && told[0].contains("2 of 2 tests failed"), "{told:?}");
    // Without an earlier answer the failure itself is kept
    let runs = run("flaky").await;
    assert!(runs.iter().all(|r| r[0].model_id == "flaky" && r[0].error.is_some() && r[0].mark.is_none()));

    // A model that can't be loaded beside the others ends the run, and nothing is held against it
    let mut cfg = r.core.config.read().await.clone();
    for p in cfg.profiles.values_mut() {
        p.max_concurrent_models = 1;
        p.auto_unload_on_switch = false;
    }
    r.core.update_config(cfg).await.unwrap();
    notices();
    let runs = run("held").await;
    assert!(runs.iter().flatten().all(|r| r.model_id != "held"));
    let told = notices();
    assert!(told.len() == 1 && told[0].contains("stopped at 1 of 2") && told[0].contains("Unload"), "{told:?}");
    assert_eq!(r.core.list_chats().await.unwrap().len(), 2, "no chat of a test is left");

    // Short of memory: it waits, and says so
    r.core.runner.set_memory(MemoryState::Tight);
    r.core.run_tests("echo", None, None).await.unwrap();
    let begun = Instant::now();
    loop {
        let progress = r.core.tests_running().await.unwrap();
        assert_eq!((progress.at, progress.total, progress.model_id.as_str()), (1, 2, "echo"));
        if progress.waits_for == Some("memory") {
            break;
        }
        assert!(begun.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    r.core.stop_tests().await;

    // Right, then not: the answer no longer counts as the right one, here and for other models
    let expected = async || db.list_tests().await.unwrap().pop().unwrap();
    db.mark_answer(&answers[0], Some(Mark::Right)).await.unwrap();
    let case = expected().await;
    assert_eq!(case.expected.as_deref(), Some("ok"));
    let mark_of = |case: &glass_core::db::test_set::TestCase, model: &str| {
        case.runs.iter().find(|r| r.model_id == model).unwrap().mark
    };
    assert_eq!(mark_of(&case, "thinker"), Some(Mark::Wrong), "the user's own mark stays");
    db.mark_test_run(&case.runs.iter().find(|r| r.model_id == "thinker").unwrap().id, None).await.unwrap();
    db.set_expected(&case.id, Some("OK ")).await.unwrap();
    assert_eq!(mark_of(&expected().await, "thinker"), Some(Mark::Right), "the same words count by themselves");
    db.set_expected(&case.id, Some("ok")).await.unwrap();
    db.mark_answer(&answers[0], Some(Mark::Wrong)).await.unwrap();
    let case = expected().await;
    assert_eq!((case.expected.as_deref(), mark_of(&case, "thinker")), (None, None));
    // What the user wrote is never taken away
    db.set_expected(&case.id, Some("forty-two")).await.unwrap();
    db.mark_answer(&answers[0], None).await.unwrap();
    assert_eq!(expected().await.expected.as_deref(), Some("forty-two"));
}

/// What an agent reads about a long chat is the same after GLASSROOM was closed.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_left_out_is_known_after_a_restart() {
    let r = Rig::new().await;
    let log = |n: usize, words: usize| AttachedFile {
        path: format!("/tmp/part{n}.log"),
        lines: None,
        text: "word ".repeat(words),
        tokens: words as u32,
        part_of: None,
    };
    let mut chat_id = None;
    let mut last = String::new();
    for n in 1..=3 {
        let mut req = ask("echo", "claude");
        req.files = vec![log(n, 1500)];
        req.chat_id = chat_id.clone();
        let (job, done) = r.core.start_chat_turn(req).await.unwrap();
        assert_eq!(done.await.unwrap().status, "completed");
        chat_id = Some(job.chat.id.clone());
        last = job.job_id;
    }
    let before = r.core.get_job_status(&last).await.unwrap();
    assert!(before.history_trimmed == 4 && before.files_left_out == ["/tmp/part1.log", "/tmp/part2.log"], "{before:?}");
    assert_eq!(r.fake.chats.lock().unwrap()[0].1["repeat_penalty"], json!(1.0));

    let cfg = r.core.config.read().await.clone();
    r.core.shutdown().await;
    let again = GlassCore::with_paths(cfg, &r.dir.join("g.db")).await.unwrap();
    let after = again.runner.find_delegated_job(Some(&last), None).await.unwrap().unwrap();
    assert_eq!(after.history_trimmed, before.history_trimmed);
    assert_eq!(after.files_left_out, before.files_left_out);
}

/// Jobs from a file, one level of thinking for all, and no job for comparing and training.
#[tokio::test(flavor = "multi_thread")]
async fn a_test_set_can_be_imported_and_compared_fairly() {
    let r = Rig::new().await;
    let db = &r.core.db;
    let starter = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/test-set/jobs-seed1.jsonl");
    let starter = std::fs::read_to_string(starter).unwrap();
    let done = r.core.import_tests(&starter).await.unwrap();
    assert_eq!((done.added, done.already_there), (12, 0));
    let mut cases = db.list_tests().await.unwrap();
    cases.reverse();
    let ids: Vec<&str> = cases.iter().map(|c| c.id.as_str()).collect();
    assert_eq!((ids[0], ids[11]), ("start-1-01", "start-1-12"), "in the order of the file");
    assert!(cases.iter().all(|c| c.origin == "agent" && c.expected.is_some() && !c.for_training));
    assert!(cases[0].files[0].tokens > 1000);
    let again = r.core.import_tests(&starter).await.unwrap();
    assert_eq!((again.added, again.already_there), (0, 12));

    // Out and in again: the same jobs
    db.use_test_for_training("start-1-02", true).await.unwrap();
    let part = "{\"id\": \"part\", \"task\": \"Why?\", \"thinking_asked_for\": \"low\", \"first_answer\": {\"text\": \"So.\", \"thinking\": \"Hm\"}, \"context\": \"Notes\", \"files\": [{\"name\": \"/a (b)/c.log (lines 3-9)\", \"text\": \"x\"}]}";
    r.core.import_tests(part).await.unwrap();
    let exported = std::fs::read_to_string(r.core.export_tests(&r.dir).await.unwrap()).unwrap();
    for case in db.list_tests().await.unwrap() {
        db.delete_test(&case.id).await.unwrap();
    }
    r.core.import_tests(&exported).await.unwrap();
    let twice = std::fs::read_to_string(r.core.export_tests(&r.dir).await.unwrap()).unwrap();
    assert_eq!(exported, twice);
    assert!(exported.contains("\"thinking\":\"Hm\""), "training needs what the model thought");
    let part = db.list_tests().await.unwrap().remove(0);
    assert_eq!((part.files[0].path.as_str(), part.files[0].lines), ("/a (b)/c.log", Some((3, 9))));

    // One bad line, and nothing is taken in
    let err = r.core.import_tests("{\"task\": \"Fine\"}\n\n{\"id\": 3}\n").await.unwrap_err().to_string();
    assert!(err.contains("Nothing was imported. Line 3"), "{err}");
    assert!(r.core.import_tests("\n").await.is_err());
    assert_eq!(db.list_tests().await.unwrap().len(), 13);

    // Everything thinks the same, whatever a job asked for. Examples for training stay out
    for case in db.list_tests().await.unwrap().iter().filter(|c| c.id != "part" && c.id != "start-1-02") {
        db.delete_test(&case.id).await.unwrap();
    }
    let err = r.core.run_tests("echo", None, Some(Reasoning::High)).await.unwrap_err().to_string();
    assert!(err.contains("can't be set to thinking"), "{err}");
    r.core.run_tests("thinker", None, Some(Reasoning::High)).await.unwrap();
    let begun = Instant::now();
    while r.core.tests_running().await.is_some() {
        assert!(begun.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let cases = db.list_tests().await.unwrap();
    let runs = |id: &str| cases.iter().find(|c| c.id == id).unwrap().runs.clone();
    assert_eq!(runs("part")[0].reasoning.as_deref(), Some("high"));
    assert!(runs("start-1-02").is_empty());

    // What the model thought before its answer is kept with the job, for training
    db.create_chat("c", "c", "me", None, None, "echo", "completed").await.unwrap();
    for (id, role) in [("q", "user"), ("a", "assistant")] {
        db.insert_message(id, "c", role).await.unwrap();
    }
    for (n, message, kind, text) in [(0, "q", "text", "Two and two?"), (0, "a", "thought", "Add them."), (1, "a", "text", "Four")] {
        db.upsert_block(&glass_core::db::MessageBlockRecord {
            id: format!("{message}{n}"),
            message_id: message.into(),
            seq_index: n,
            block_type: kind.into(),
            content: text.into(),
            metadata_json: "{}".into(),
        })
        .await
        .unwrap();
    }
    db.set_outcome("a", "completed").await.unwrap();
    r.core.save_test("a").await.unwrap();
    let kept = db.list_tests().await.unwrap().into_iter().find(|c| c.id == "a").unwrap();
    assert_eq!((kept.answer.as_str(), kept.thinking.as_deref()), ("Four", Some("Add them.")));

    // Each run says what the model was given, not what the job asked for
    for (model, given) in [("echo", None), ("switch", Some("high")), ("levels", Some("low"))] {
        r.core.run_tests(model, Some("part".into()), None).await.unwrap();
        let begun = Instant::now();
        while r.core.tests_running().await.is_some() {
            assert!(begun.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let case = db.list_tests().await.unwrap().into_iter().find(|c| c.id == "part").unwrap();
        let run = case.runs.iter().find(|r| r.model_id == model).unwrap();
        assert_eq!(run.reasoning.as_deref(), given, "{model}");
    }
}
