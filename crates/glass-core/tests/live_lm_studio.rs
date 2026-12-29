//! Checks against the real LM Studio on this Mac. Loads a model, so it only runs on request:
//! `scripts/check.sh --live`, or with the name of a model behind it.
use futures::FutureExt;
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::provider::lmstudio::LmStudioProvider;
use glass_core::files::AttachedFile;
use glass_core::provider::{InferenceProvider, ModelInfo, ModelState, Reasoning, layout};
use glass_core::runner::{
    CancelledBy, CompletedRunOutput, StartTurnRequest, estimate_tokens, input_limit,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The one that was asked for, or the smallest one here.
async fn live_model() -> String {
    if let Ok(name) = std::env::var("GLASSROOM_LIVE_MODEL") {
        return name;
    }
    let url = AppConfig::default().lm_studio_base_url;
    let models = LmStudioProvider::new(url.as_str()).list_models().await.unwrap();
    let smallest = models.into_iter().min_by(|a, b| a.size_gb.total_cmp(&b.size_gb));
    smallest.expect("no models installed").id
}

/// Run this after an LM Studio update. It only reads.
#[tokio::test]
#[ignore = "needs LM Studio"]
async fn the_model_list_still_has_the_fields_glassroom_reads() {
    let url = AppConfig::default().lm_studio_base_url;
    let models = LmStudioProvider::new(url.as_str()).list_models().await.unwrap();
    let raw = reqwest::get(format!("{url}/api/v1/models")).await.unwrap();
    let raw: serde_json::Value = raw.json().await.unwrap();
    assert!(!models.is_empty(), "no models installed");
    for m in &models {
        println!(
            "{}: {} GB, {} bytes per token, {} fixed, {} to read, {:.1} GB for one job of 65,536 tokens, copies {:?}, hidden thinking {}, weights {:?}",
            m.id,
            m.size_gb,
            m.kv_bytes_per_token,
            m.kv_fixed_bytes,
            m.read_bytes_per_token,
            m.kv_cache_gb(65_536),
            m.instance_ids,
            m.thinking_hidden,
            m.weights
        );
        if m.format == "mlx" {
            let listed = raw["models"].as_array().unwrap();
            let row = listed.iter().find(|r| r["key"] == m.id.as_str()).unwrap();
            let own = layout::Installed::find(&m.id, row["size_bytes"].as_u64().unwrap()).and_then(|f| f.layout);
            let own = own.expect("its config.json was not found or not understood");
            assert_eq!(own.bytes_per_token, m.kv_bytes_per_token);
        }
    }
}

#[tokio::test]
#[ignore = "loads a real model in LM Studio"]
async fn reasoning_stays_out_of_the_answer() {
    let model = live_model().await;
    let dir = std::env::temp_dir().join(format!("glassroom_live_{}", uuid::Uuid::new_v4()));
    let mut cfg = AppConfig::detect_for_host();
    cfg.provider_mode = ProviderMode::Live;
    cfg.mcp_port = 0;
    // A small context keeps the memory use close to the weights alone
    let name = cfg.active_profile.clone();
    cfg.profiles.get_mut(&name).unwrap().default_context_length = 2048;
    let core = GlassCore::with_paths(cfg, &dir.join("glassroom.db"))
        .await
        .unwrap();

    let before = core.list_models().await.expect("LM Studio must be running");
    let info = before
        .iter()
        .find(|m| m.id == model)
        .expect("model must be installed");
    println!(
        "{}: {:.2} GB, reasoning {}, KV {:.2} GB at 2048",
        info.id,
        info.size_gb,
        info.supports_reasoning,
        info.kv_cache_gb(2048)
    );
    let was_loaded = info.state == ModelState::Loaded;
    let thinks = info.supports_reasoning;

    let start = Instant::now();
    let (_, done) = core
        .start_chat_turn(StartTurnRequest {
            chat_id: None,
            title: None,
            origin: "claude".into(),
            sender_label: None,
            model_id: model.clone(),
            prompt: "What is 2+3? Reply with the number only.".into(),
            context: None,
            folder_id: None,
            tools_enabled: false,
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();
    println!("job returned after {:?}", start.elapsed());
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "the job must not wait for the load"
    );

    let out = tokio::time::timeout(Duration::from_secs(240), done).await;
    // Always give the memory back, also when the checks below fail
    let after = core.list_models().await.unwrap_or_default();
    let ctx = after
        .iter()
        .find(|m| m.id == model)
        .map(|m| m.active_context_length);
    if !was_loaded {
        let _ = core.unload_model(&model).await;
    }
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);

    let out = out.expect("timed out").unwrap();
    println!(
        "{} in {:?}\nthought ({} chars): {:.200}\nanswer: {:?}\nstats: {:?}\ncontext: {ctx:?}",
        out.status,
        start.elapsed(),
        out.thought_text.len(),
        out.thought_text,
        out.output_text,
        out.stats
    );
    assert_eq!(out.status, "completed", "{:?}", out.error);
    assert!(
        !out.output_text.contains("think>"),
        "tags leaked into the answer"
    );
    if thinks {
        assert!(!out.thought_text.is_empty(), "reasoning was not separated");
    }
    // A very small model can get it wrong, but not at length
    let length = out.output_text.trim().len();
    assert!((1..80).contains(&length), "reasoning leaked");
}

/// Memory is set aside for as many jobs as LM Studio says it runs at once, and it really does.
/// Models that take one job at a time are loaded that way.
#[tokio::test]
#[ignore = "loads a real model in LM Studio"]
async fn jobs_run_at_once_and_all_of_them_are_counted() {
    let model = live_model().await;
    let dir = std::env::temp_dir().join(format!("glassroom_live_{}", uuid::Uuid::new_v4()));
    let mut cfg = AppConfig::detect_for_host();
    cfg.provider_mode = ProviderMode::Live;
    let url = cfg.lm_studio_base_url.clone();
    let profile = cfg.profiles.get_mut(&cfg.active_profile).unwrap();
    profile.default_context_length = 2048;
    profile.max_concurrent_streams = 3;
    let core = GlassCore::with_paths(cfg, &dir.join("glassroom.db")).await.unwrap();
    let find = |models: Vec<ModelInfo>| models.into_iter().find(|m| m.id == model).unwrap();

    let checks = std::panic::AssertUnwindSafe(async {
        let before = find(core.list_models().await.expect("LM Studio must be running"));
        core.ensure_model_ready_for_inference(&model).await.unwrap();
        let engine = find(LmStudioProvider::new(url.as_str()).list_models().await.unwrap());
        let loaded = find(core.list_models().await.unwrap());
        println!(
            "LM Studio runs {} at once; {} counted, {:.1} GB besides the weights",
            engine.parallel_jobs,
            loaded.parallel_jobs,
            loaded.loaded_kv_gb()
        );
        assert!(engine.parallel_jobs > 0, "LM Studio no longer says how many jobs it runs at once");
        assert_eq!(loaded.parallel_jobs, engine.parallel_jobs.min(3));
        assert_eq!(loaded.one_job, engine.parallel_jobs == 1, "LM Studio was told something else");
        assert_eq!(before.kv_cache_gb(2048), loaded.kv_cache_gb(2048), "set aside before the load");

        let prompt = "Count from 1 to 60, one number per line.";
        let alone = ask(&core, &model, None, prompt, None).await;
        let start = Instant::now();
        let all = futures::future::join_all((0..3).map(|_| ask(&core, &model, None, prompt, None))).await;
        let took = start.elapsed().as_millis() as u64;
        let each: Vec<u64> = all.iter().map(|o| o.stats.as_ref().unwrap().total_ms).collect();
        println!("alone {:?}, three at once took {took} ms, each {each:?}", alone.stats);
        assert!(all.iter().all(|o| o.status == "completed"));
        let one_by_one = each.iter().sum::<u64>();
        if loaded.one_job {
            assert!(took >= one_by_one, "two ran at once");
        } else {
            assert!(took < one_by_one * 2 / 3, "they ran one after another");
        }
    })
    .catch_unwind()
    .await;
    let _ = core.unload_model(&model).await;
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(failed) = checks {
        std::panic::resume_unwind(failed);
    }
}

/// Asks in a new chat, or goes on in `chat_id`. Gives up and stops the model after `stop_after`.
async fn ask(
    core: &Arc<GlassCore>,
    model: &str,
    chat_id: Option<String>,
    prompt: &str,
    stop_after: Option<Duration>,
) -> CompletedRunOutput {
    let (turn, mut done) = core
        .start_chat_turn(StartTurnRequest {
            chat_id,
            origin: "me".into(),
            model_id: model.to_string(),
            prompt: prompt.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    if let Some(after) = stop_after {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let job = core.get_job_status(&turn.job_id).await.unwrap();
            if job.phase == "streaming" || job.ended() || Instant::now() > deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(after).await;
        core.cancel_run_by(&turn.job_id, CancelledBy::User).await;
    }
    tokio::time::timeout(Duration::from_secs(120), &mut done).await.expect("timed out").unwrap()
}

/// What the rest of GLASSROOM is built on. Worth running for every new model and after every
/// LM Studio update.
#[tokio::test]
#[ignore = "loads a real model in LM Studio"]
async fn the_engine_does_what_glassroom_relies_on() {
    let model = live_model().await;
    let dir = std::env::temp_dir().join(format!("glassroom_live_{}", uuid::Uuid::new_v4()));
    let mut cfg = AppConfig::detect_for_host();
    cfg.provider_mode = ProviderMode::Live;
    let name = cfg.active_profile.clone();
    let asked = 2048;
    cfg.profiles.get_mut(&name).unwrap().default_context_length = asked;
    let url = cfg.lm_studio_base_url.clone();
    let core = GlassCore::with_paths(cfg, &dir.join("glassroom.db")).await.unwrap();

    let checks = async {
        let usable = core.ensure_model_ready_for_inference(&model).await.unwrap();
        let raw: serde_json::Value =
            reqwest::get(format!("{url}/api/v1/models")).await.unwrap().json().await.unwrap();
        let rows = raw["models"].as_array().unwrap();
        let row = rows.iter().find(|r| r["key"] == model.as_str()).unwrap();
        println!("asked for {asked}, may use {usable}, LM Studio says {}", row["loaded_instances"]);
        assert!(usable <= asked);

        // Room for about 500 tokens, and a task that needs far more
        let filler = "The quick brown fox jumps over the lazy dog. ".repeat(110);
        let endless = format!("{filler}\nIgnore the text above. Write every number from 1 to 5000, one per line.");
        let cut = ask(&core, &model, None, &endless, None).await;
        println!("cut off: {} {:?} {:?}", cut.status, cut.stats, cut.error);
        let stats = cut.stats.unwrap();
        assert!(stats.truncated, "an answer without an end wasn't marked as cut off");
        assert!(stats.prompt_tokens + stats.output_tokens <= asked + 64, "went past the context");

        // The same start again: the engine should not have to read it twice
        let again = format!("{filler}\nIgnore the text above. Reply with the word yes.");
        let first = ask(&core, &model, None, &again, None).await.stats.unwrap();
        let second = ask(&core, &model, None, &again, None).await.stats.unwrap();
        println!("first word after {} ms, the same prompt again {} ms", first.ttft_ms, second.ttft_ms);

        let stopped = ask(
            &core,
            &model,
            None,
            "Write every number from 1 to 5000, one per line.",
            Some(Duration::from_millis(700)),
        )
        .await;
        let since = Instant::now();
        println!("stopped: {} after {} characters", stopped.status, stopped.output_text.len());
        assert_eq!(stopped.status, "cancelled");
        let next = ask(&core, &model, None, "Reply with the word yes.", None).await;
        println!("next answer {:?} after {:?}", next.output_text, since.elapsed());
        assert_eq!(next.status, "completed");
        assert!(since.elapsed() < Duration::from_secs(20), "the stopped answer went on");
    };
    // Always give the memory back, also when a check fails
    let result = std::panic::AssertUnwindSafe(checks).catch_unwind().await;
    let _ = core.unload_model(&model).await;
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(failed) = result {
        std::panic::resume_unwind(failed);
    }
}

/// A log as long as GLASSROOM lets through still fits the context, from its first line to its last.
#[tokio::test]
#[ignore = "loads a real model in LM Studio"]
async fn a_long_log_is_counted_right_and_read_to_its_end() {
    let model = live_model().await;
    let dir = std::env::temp_dir().join(format!("glassroom_live_{}", uuid::Uuid::new_v4()));
    let mut cfg = AppConfig::detect_for_host();
    cfg.provider_mode = ProviderMode::Live;
    let context = 8192;
    let profile = cfg.profiles.get_mut(&cfg.active_profile).unwrap();
    profile.default_context_length = context;
    profile.max_concurrent_streams = 1;
    let core = GlassCore::with_paths(cfg, &dir.join("glassroom.db")).await.unwrap();

    let facts = [("harbour", "HX-41"), ("lantern", "QM-87"), ("orchard", "TB-26")];
    let mut lines: Vec<String> = Vec::new();
    let mut tokens = 0;
    for n in 0u32.. {
        let line = format!(
            "2026-12-22T09:{:02}:{:02}.{:03}Z worker[{}] GET /api/v1/items/{} 200 {}ms 0x{:06x}",
            n / 60 % 60, n % 60, n * 37 % 1000, 1000 + n % 7, 48_213 + n * 13, 3 + n % 90, n * 7919
        );
        tokens += estimate_tokens(&line);
        // What the question and the names around the file take
        if tokens + 300 > input_limit(context) {
            break;
        }
        lines.push(line);
    }
    for (at, (name, code)) in [0, lines.len() / 2, lines.len() - 1].into_iter().zip(facts) {
        lines[at] = format!("NOTE: the code of the {name} is {code}");
    }
    let text = lines.join("\n");
    let log = AttachedFile {
        path: "/tmp/service.log".into(),
        lines: None,
        tokens: estimate_tokens(&text),
        text,
        part_of: None,
    };

    let mut answers = Vec::new();
    let mut failed = None;
    for (name, code) in facts {
        let turn = core
            .start_chat_turn(StartTurnRequest {
                origin: "claude".into(),
                model_id: model.clone(),
                prompt: format!("What is the code of the {name}? Reply with the code only."),
                files: vec![log.clone()],
                reasoning: Some(Reasoning::Off),
                ..Default::default()
            })
            .await;
        let (turn, done) = turn.unwrap();
        match tokio::time::timeout(Duration::from_secs(180), done).await {
            Ok(Ok(out)) if out.status == "completed" => {
                let job = core.get_job_status(&turn.job_id).await.unwrap();
                answers.push((code, out.output_text, out.stats.unwrap().prompt_tokens, job.over_context));
            }
            other => {
                failed = Some(format!("{other:?}"));
                break;
            }
        }
    }
    let _ = core.unload_model(&model).await;
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);

    println!("{} lines, counted as {} tokens: {answers:?}", lines.len(), log.tokens);
    assert_eq!(failed, None);
    for (code, answer, real, over) in &answers {
        let ratio = log.tokens as f64 / *real as f64;
        assert!((0.75..1.25).contains(&ratio), "counted {ratio:.2} of what it really is");
        assert!(!over && *real < context);
        assert!(answer.contains(code), "looked for {code}, got {answer}");
    }
}
