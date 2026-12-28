use super::{
    ChatStreamRequest, InferenceProvider, LoadProgressUpdate, ModelFamily, ModelInfo, ModelState,
    ProgressStream, Reasoning, RunStats, StreamBlock, StreamBlockReceiver,
};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, RwLock};

pub struct MockEngineProvider {
    models: Arc<RwLock<Vec<ModelInfo>>>,
}

impl Default for MockEngineProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MockEngineProvider {
    pub async fn add_model(&self, model: ModelInfo) {
        let mut guard = self.models.write().await;
        if !guard.iter().any(|m| m.id == model.id) {
            guard.push(model);
        }
    }

    pub fn new() -> Self {
        let initial_models = vec![
            ModelInfo {
                id: "mistral-5-nano-mlx".to_string(),
                display_name: "Mistral 5 Nano".to_string(),
                family: ModelFamily::Mistral,
                architecture: "Mistral3-Dense".to_string(),
                quantization: "MLX 4-bit".to_string(),
                format: "mlx".to_string(),
                size_gb: 63.0,
                loaded_vram_gb: 63.0,
                max_context_length: 131072,
                active_context_length: 32768,
                reported_context_length: 0,
                state: ModelState::Loaded,
                load_progress_pct: 100.0,
                avg_tok_per_sec: 64.2,
                avg_ttft_ms: 480,
                total_runs: 42,
                ttft_history_ms: vec![520, 495, 470, 510, 460, 445, 480, 455],
                tok_history: vec![61.4, 63.2, 65.8, 62.9, 64.5, 66.1, 64.2, 65.0],
                supports_tools: true,
                supports_reasoning: true,
                reasoning_options: ["off", "on"].map(String::from).to_vec(),
                reasoning_default: Some("on".to_string()),
                thinking_hidden: false,
                weights: None,
                instance_ids: vec!["mock-inst-mistral-5".to_string()],
                kv_bytes_per_token: 0,
                kv_fixed_bytes: 0,
                parallel_jobs: 0,
                read_bytes_per_token: 0,
                pile_bytes_per_token: 0,
                one_job: false,
                layout_known: true,
                work_bytes: 0,
                active_param_ratio: 1.0,
            }.with_sizing(None),
            ModelInfo {
                id: "qwen4-35b-a3b-fp8".to_string(),
                display_name: "Qwen4 35B A3B".to_string(),
                family: ModelFamily::Qwen,
                architecture: "Qwen4-MoE".to_string(),
                quantization: "FP8".to_string(),
                format: "mlx".to_string(),
                size_gb: 61.0,
                loaded_vram_gb: 0.0,
                max_context_length: 131072,
                active_context_length: 65536,
                reported_context_length: 0,
                state: ModelState::Unloaded,
                load_progress_pct: 0.0,
                avg_tok_per_sec: 78.5,
                avg_ttft_ms: 390,
                total_runs: 31,
                ttft_history_ms: vec![410, 395, 380, 405, 375, 390, 385, 370],
                tok_history: vec![75.1, 77.8, 79.4, 78.2, 80.1, 77.9, 78.5, 79.8],
                supports_tools: true,
                supports_reasoning: true,
                reasoning_options: ["off", "on"].map(String::from).to_vec(),
                reasoning_default: Some("on".to_string()),
                thinking_hidden: false,
                weights: None,
                instance_ids: Vec::new(),
                kv_bytes_per_token: 0,
                kv_fixed_bytes: 0,
                parallel_jobs: 0,
                read_bytes_per_token: 0,
                pile_bytes_per_token: 0,
                one_job: false,
                layout_known: true,
                work_bytes: 0,
                active_param_ratio: 1.0,
            }.with_sizing(None),
            ModelInfo {
                id: "qwen3-coder-next-4bit".to_string(),
                display_name: "Qwen3 Coder Next".to_string(),
                family: ModelFamily::Qwen,
                architecture: "Qwen3-Coder".to_string(),
                quantization: "MLX 4-bit".to_string(),
                format: "mlx".to_string(),
                size_gb: 48.0,
                loaded_vram_gb: 0.0,
                max_context_length: 65536,
                active_context_length: 32768,
                reported_context_length: 0,
                state: ModelState::Unloaded,
                load_progress_pct: 0.0,
                avg_tok_per_sec: 71.0,
                avg_ttft_ms: 420,
                total_runs: 58,
                ttft_history_ms: vec![450, 435, 415, 425, 405, 418, 420, 410],
                tok_history: vec![68.4, 70.1, 72.3, 71.5, 70.8, 72.0, 71.0, 72.4],
                supports_tools: true,
                supports_reasoning: true,
                reasoning_options: ["off", "on"].map(String::from).to_vec(),
                reasoning_default: Some("on".to_string()),
                thinking_hidden: false,
                weights: None,
                instance_ids: Vec::new(),
                kv_bytes_per_token: 0,
                kv_fixed_bytes: 0,
                parallel_jobs: 0,
                read_bytes_per_token: 0,
                pile_bytes_per_token: 0,
                one_job: false,
                layout_known: true,
                work_bytes: 0,
                active_param_ratio: 1.0,
            }.with_sizing(None),
            ModelInfo {
                id: "gemma-4-12b-mlx".to_string(),
                display_name: "Gemma 4 12B".to_string(),
                family: ModelFamily::Gemma,
                architecture: "Gemma4-Dense".to_string(),
                quantization: "MLX 8-bit".to_string(),
                format: "mlx".to_string(),
                size_gb: 7.6,
                loaded_vram_gb: 0.0,
                max_context_length: 32768,
                active_context_length: 16384,
                reported_context_length: 0,
                state: ModelState::Unloaded,
                load_progress_pct: 0.0,
                avg_tok_per_sec: 112.4,
                avg_ttft_ms: 210,
                total_runs: 27,
                ttft_history_ms: vec![235, 220, 205, 215, 198, 210, 204, 195],
                tok_history: vec![108.5, 110.2, 113.8, 111.9, 114.2, 112.4, 113.1, 115.0],
                supports_tools: true,
                supports_reasoning: true,
                reasoning_options: ["off", "on"].map(String::from).to_vec(),
                reasoning_default: Some("on".to_string()),
                thinking_hidden: false,
                weights: None,
                instance_ids: Vec::new(),
                kv_bytes_per_token: 0,
                kv_fixed_bytes: 0,
                parallel_jobs: 0,
                read_bytes_per_token: 0,
                pile_bytes_per_token: 0,
                one_job: false,
                layout_known: true,
                work_bytes: 0,
                active_param_ratio: 1.0,
            }.with_sizing(None),
        ];

        Self {
            models: Arc::new(RwLock::new(initial_models)),
        }
    }
}

#[async_trait]
impl InferenceProvider for MockEngineProvider {
    fn is_mock(&self) -> bool {
        true
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        Ok(self.models.read().await.clone())
    }

    async fn load_model(&self, model_id: &str, context_length: u32) -> Result<ProgressStream> {
        {
            let mut guard = self.models.write().await;
            let model = guard
                .iter_mut()
                .find(|m| m.id == model_id)
                .ok_or_else(|| anyhow!("Model not found: {model_id}"))?;

            if model.state == ModelState::Loaded {
                model.active_context_length = context_length.min(model.max_context_length);
                let (tx, rx) = mpsc::channel(4);
                let _ = tx
                    .send(LoadProgressUpdate {
                        model_id: model_id.to_string(),
                        pct: 100.0,
                        done: true,
                        failed: false,
                        error: None,
                        context_length: None,
                        instance_id: None,
                    })
                    .await;
                return Ok(rx);
            }

            model.state = ModelState::Loading;
            model.load_progress_pct = 0.0;
            model.active_context_length = context_length.min(model.max_context_length);
        }

        let (tx, rx) = mpsc::channel(32);
        let models = Arc::clone(&self.models);
        let id = model_id.to_string();

        tokio::spawn(async move {
            // 1.5s realistic simulated weight-mapping progress
            let steps = 15;
            for step in 1..=steps {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let pct = ((step as f32 / steps as f32) * 100.0).min(100.0);
                let done = step == steps;
                {
                    let mut guard = models.write().await;
                    if let Some(m) = guard.iter_mut().find(|m| m.id == id) {
                        m.load_progress_pct = pct;
                        if done {
                            m.state = ModelState::Loaded;
                            m.loaded_vram_gb = m.size_gb;
                            m.instance_ids = vec![format!("mock-inst-{id}")];
                        }
                    }
                }
                if tx
                    .send(LoadProgressUpdate {
                        model_id: id.clone(),
                        pct,
                        done,
                        failed: false,
                        error: None,
                        context_length: None,
                        instance_id: None,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });

        Ok(rx)
    }

    async fn unload_model(&self, model_id: &str) -> Result<()> {
        {
            let mut guard = self.models.write().await;
            let model = guard
                .iter_mut()
                .find(|m| m.id == model_id)
                .ok_or_else(|| anyhow!("Model not found: {model_id}"))?;
            model.state = ModelState::Unloading;
        }
        tokio::time::sleep(Duration::from_millis(280)).await;
        {
            let mut guard = self.models.write().await;
            if let Some(m) = guard.iter_mut().find(|m| m.id == model_id) {
                m.state = ModelState::Unloaded;
                m.load_progress_pct = 0.0;
                m.loaded_vram_gb = 0.0;
                m.instance_ids.clear();
            }
        }
        Ok(())
    }

    async fn stream_chat(&self, req: ChatStreamRequest) -> Result<StreamBlockReceiver> {
        let (tx, rx) = mpsc::channel(128);
        let models = Arc::clone(&self.models);

        tokio::spawn(async move {
            let started = Instant::now();
            let prompt = req
                .messages
                .last()
                .map(|m| m.content.clone())
                .unwrap_or_else(|| "Analyze local repository state.".to_string());

            // Auto-load if unloaded
            let needs_load = {
                let guard = models.read().await;
                guard
                    .iter()
                    .find(|m| m.id == req.model_id)
                    .map(|m| m.state != ModelState::Loaded)
                    .unwrap_or(false)
            };

            if needs_load {
                for step in [20.0, 45.0, 75.0, 100.0] {
                    let _ = tx
                        .send(StreamBlock::LoadProgress {
                            pct: step,
                            model_id: req.model_id.clone(),
                        })
                        .await;
                    tokio::time::sleep(Duration::from_millis(160)).await;
                }
                let mut guard = models.write().await;
                if let Some(m) = guard.iter_mut().find(|m| m.id == req.model_id) {
                    m.state = ModelState::Loaded;
                    m.load_progress_pct = 100.0;
                    m.loaded_vram_gb = m.size_gb;
                }
            }

            // Prompt eval
            for pct in [35.0, 78.0, 100.0] {
                let _ = tx.send(StreamBlock::PromptEval { pct, expected_ms: None }).await;
                tokio::time::sleep(Duration::from_millis(90)).await;
            }

            let ttft_ms = started.elapsed().as_millis() as u32;

            // Reasoning / Thought deltas
            let thoughts = [
                format!("Parsing objective from `{}` origin: \"{}\". ", req.origin, truncate_prompt(&prompt, 84)),
                "Checking workspace layout and isolating affected modules for minimal diff blast radius. ".to_string(),
                "Evaluating token budget and selecting local verification commands before composing final response.".to_string(),
            ];
            let skip_thoughts = req.reasoning == Some(Reasoning::Off);
            for chunk in thoughts.into_iter().filter(|_| !skip_thoughts) {
                for word in chunk.split_inclusive(' ') {
                    if tx.send(StreamBlock::ThoughtDelta(word.to_string())).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(24)).await;
                }
            }

            // Optional tool calls
            if req.tools_enabled {
                let tool_id = format!("call_{}", &uuid::Uuid::new_v4().to_string()[..8]);
                let (tool_name, args_json, out, exit_code) = if req.simulate_error {
                    (
                        "cargo_check".to_string(),
                        r#"{"workspace":true,"package":"glass-core"}"#.to_string(),
                        "error[E0308]: mismatched types\n  --> crates/glass-core/src/runner/mod.rs:142:21\n   | expected `u64`, found `usize`\n\nRecovered via explicit `.try_into()` cast.".to_string(),
                        101,
                    )
                } else {
                    (
                        "rg_search".to_string(),
                        r#"{"pattern":"InferenceProvider","path":"crates/glass-core/src"}"#.to_string(),
                        "crates/glass-core/src/provider/mod.rs:94:pub trait InferenceProvider\ncrates/glass-core/src/provider/mock.rs:116:impl InferenceProvider for MockEngineProvider\ncrates/glass-core/src/provider/lmstudio.rs:48:impl InferenceProvider for LmStudioProvider".to_string(),
                        0,
                    )
                };

                let _ = tx
                    .send(StreamBlock::ToolCallStart {
                        id: tool_id.clone(),
                        name: tool_name,
                        args_json,
                    })
                    .await;
                tokio::time::sleep(Duration::from_millis(650)).await;
                let _ = tx
                    .send(StreamBlock::ToolCallResult {
                        id: tool_id,
                        output: out,
                        duration_ms: 642,
                        exit_code,
                    })
                    .await;
            }

            // Final Markdown output deltas
            let response_md = format!(
                "### Local Execution Summary (`{}`)\n\nProcessed request from **{}** using `{}` in mock telemetry mode.\n\n- **Scope:** {}\n- **Isolation:** Streamed directly over the in-process Rust broadcast bus (`glass-core`) with zero external broker hops.\n\n```rust\n// Verified local pipeline contract\npub async fn dispatch_local_run(model: &str, ctx: u32) -> anyhow::Result<()> {{\n    tracing::info!(%model, ctx, \"streaming over Tauri IPC Channel\");\n    Ok(())\n}}\n```\n\nReady for follow-up or split-view inspection.",
                req.origin.to_uppercase(),
                req.origin,
                req.model_id,
                truncate_prompt(&prompt, 110)
            );

            let mut output_tokens: u32 = 0;
            for piece in response_md.split_inclusive(' ') {
                output_tokens += 1;
                if tx.send(StreamBlock::TextDelta(piece.to_string())).await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(16)).await;
            }

            if req.tools_enabled {
                let diff = crate::diff::mock_coding_diff(&req.origin, &req.model_id);
                let _ = tx.send(StreamBlock::FileDiff(diff)).await;
            }

            let total_ms = started.elapsed().as_millis() as u64;
            let gen_secs = ((total_ms.saturating_sub(ttft_ms as u64)).max(200) as f32) / 1000.0;
            let tok_per_sec = ((output_tokens as f32) / gen_secs).clamp(48.0, 118.0);

            let _ = tx
                .send(StreamBlock::RunStats(RunStats {
                    tok_per_sec: (tok_per_sec * 10.0).round() / 10.0,
                    ttft_ms,
                    prompt_tokens: (prompt.len() as u32 / 4).max(24),
                    output_tokens,
                    total_ms,
                    response_id: Some(format!("resp_mock_{}", &uuid::Uuid::new_v4().to_string()[..8])),
                    truncated: false,
                }))
                .await;
        });

        Ok(rx)
    }
}

fn truncate_prompt(s: &str, max_len: usize) -> String {
    if s.chars().count() <= max_len {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_len).collect();
        out.push('…');
        out
    }
}
