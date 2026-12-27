use super::layout::{self, ContextLayout};
use super::{
    ChatStreamRequest, InferenceProvider, LoadProgressUpdate, ModelFamily, ModelInfo, ModelState,
    ProgressStream, Reasoning, RunStats, StreamBlock, StreamBlockReceiver,
};
use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const FIRST_TOKEN_TIMEOUT: Duration = Duration::from_secs(600);
const BETWEEN_CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
const LIST_MODELS_TIMEOUT: Duration = Duration::from_secs(10);
const LOAD_MODEL_TIMEOUT: Duration = Duration::from_secs(600);
/// After an answer was broken off, before the same model gets the next request. LM Studio's engine
/// has crashed when both came within a second (lmstudio-bug-tracker #2594).
const PAUSE_AFTER_BREAKING_OFF: Duration = Duration::from_secs(2);

pub struct LmStudioProvider {
    base_url: String,
    client: reqwest::Client,
    first_token_timeout: Duration,
    idle_timeout: Duration,
    /// What LM Studio reports about each model's reasoning
    reasoning: Mutex<HashMap<String, ReasoningSupport>>,
    /// Context memory read from each model's files, by key and size
    layouts: Mutex<HashMap<(String, u64), Option<ContextLayout>>>,
    /// When an answer of each model was last broken off
    broken_off: Arc<Mutex<HashMap<String, Instant>>>,
}

impl LmStudioProvider {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self::with_timeouts(base_url, FIRST_TOKEN_TIMEOUT, BETWEEN_CHUNK_TIMEOUT)
    }

    pub fn with_idle_timeout(base_url: impl Into<String>, idle_timeout: Duration) -> Self {
        Self::with_timeouts(base_url, idle_timeout, idle_timeout)
    }

    pub fn with_timeouts(
        base_url: impl Into<String>,
        first_token_timeout: Duration,
        idle_timeout: Duration,
    ) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .pool_idle_timeout(Duration::from_secs(15))
            .tcp_keepalive(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            client,
            first_token_timeout,
            idle_timeout,
            reasoning: Mutex::new(HashMap::new()),
            layouts: Mutex::new(HashMap::new()),
            broken_off: Arc::default(),
        }
    }

    fn starts_in_think(&self, model_id: &str) -> bool {
        model_starts_in_think(model_id) || self.reasoning_support(model_id).always_on()
    }

    fn reasoning_support(&self, model_id: &str) -> ReasoningSupport {
        self.reasoning
            .lock()
            .map(|g| g.get(model_id).cloned().unwrap_or_default())
            .unwrap_or_default()
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Looks a model's files up once; they don't change while its size stays the same.
    async fn layout_of(&self, key: &str, size_bytes: u64) -> Option<ContextLayout> {
        let wanted = (key.to_string(), size_bytes);
        if let Some(known) = self.layouts.lock().ok()?.get(&wanted) {
            return *known;
        }
        let key = key.to_string();
        let found = tokio::task::spawn_blocking(move || {
            let found = layout::of_installed(&key, size_bytes);
            match &found {
                Some(l) => tracing::info!("{key} needs {} bytes of context memory per token", l.bytes_per_token),
                None => tracing::info!("{key} has no readable config.json; estimating its context memory"),
            }
            found
        })
        .await
        .ok()?;
        self.layouts.lock().ok()?.insert(wanted, found);
        found
    }

    /// Unloads one copy of a model.
    pub async fn unload_instance(&self, instance_id: &str) -> Result<()> {
        let resp = self
            .client
            .post(format!("{}/api/v1/models/unload", self.base_url))
            .timeout(LIST_MODELS_TIMEOUT)
            .json(&json!({ "instance_id": instance_id }))
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!(
                "LM Studio /api/v1/models/unload returned {status}: {}",
                extract_error_detail(&body)
            ));
        }
        Ok(())
    }

    fn infer_family(id: &str, arch: &str) -> ModelFamily {
        let lower = format!("{} {}", id.to_lowercase(), arch.to_lowercase());
        if lower.contains("mistral") || lower.contains("devstral") || lower.contains("ministral") {
            ModelFamily::Mistral
        } else if lower.contains("qwen") {
            ModelFamily::Qwen
        } else if lower.contains("gemma") {
            ModelFamily::Gemma
        } else if lower.contains("llama") {
            ModelFamily::Llama
        } else if lower.contains("deepseek") {
            ModelFamily::DeepSeek
        } else {
            ModelFamily::Other
        }
    }

    fn clean_display_name(id: &str) -> String {
        let tail = id.rsplit('/').next().unwrap_or(id);
        tail.replace(['-', '_'], " ")
    }
}

/// What an error answer to the model list means, as a sentence that says what to do about it.
pub(crate) fn refusal(status: reqwest::StatusCode, base_url: &str) -> String {
    match status.as_u16() {
        401 | 403 => "LM Studio requires an API token, which GLASSROOM doesn't use. Turn that off in LM Studio under Developer > Server Settings.".to_string(),
        404 => format!("What answers at {base_url} isn't LM Studio 0.4 or newer"),
        code => format!("LM Studio answered with an error (HTTP {code}) at {base_url}"),
    }
}

/// True when LM Studio gave no answer at all, so starting it may help.
pub(crate) fn is_silence(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>().is_some()
}

/// It is there, but didn't answer in time.
pub(crate) fn timed_out(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>().is_some_and(reqwest::Error::is_timeout)
}

/// Guessing at a changed list would show no models, or let a model of "0 GB" past the guardrail.
fn list_changed(what: &str) -> anyhow::Error {
    anyhow!("LM Studio's model list has changed and GLASSROOM can't read it: {what}. Look for a newer GLASSROOM, or go back to the previous LM Studio.")
}

/// Separates inline reasoning tags (`<think>`, `<thought>`, `<|thought|>`, `[THINK]`) from the
/// answer when both arrive in one stream, in pieces.
/// Tags only count before the answer starts: an answer may mention them as ordinary text.
struct ThinkTagParser {
    state: ThinkState,
    pending: String,
    close_tag: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ThinkState {
    /// Nothing but whitespace so far. `assumed` means the prompt template may have opened the tag.
    Start { assumed: bool },
    /// Probably reasoning, but only a closing tag proves it
    Assumed,
    Thinking,
    Answer,
}

const TAG_PAIRS: &[(&str, &str)] = &[
    ("<think>", "</think>"),
    ("<thought>", "</thought>"),
    ("<|thought|>", "<|/thought|>"),
    ("[THINK]", "[/THINK]"),
];
const DEFAULT_CLOSE_TAG: &str = "</think>";

#[derive(Debug, Clone, Default, PartialEq)]
struct ReasoningSupport {
    supported: bool,
    /// Empty when LM Studio doesn't say
    options: Vec<String>,
    default: Option<String>,
}

impl ReasoningSupport {
    /// LM Studio reports `{"allowed_options": ["on"], "default": "on"}`; older builds sent a bool.
    fn parse(item: &Value) -> Self {
        let Some(cap) = item.pointer("/capabilities/reasoning") else {
            return Self::default();
        };
        if let Some(supported) = cap.as_bool() {
            return Self {
                supported,
                ..Self::default()
            };
        }
        let options: Vec<String> = cap
            .get("allowed_options")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(Into::into).collect())
            .unwrap_or_default();
        Self {
            supported: options.iter().any(|o| o != "off"),
            options,
            default: cap
                .get("default")
                .and_then(Value::as_str)
                .map(ToString::to_string),
        }
    }

    fn has(&self, option: &str) -> bool {
        self.options.iter().any(|o| o == option)
    }

    /// The template of such a model opens `<think>` in the prompt, so the output may carry only
    /// the closing tag.
    fn always_on(&self) -> bool {
        self.supported && !self.options.is_empty() && !self.has("off")
    }

    /// The `reasoning` value to send to LM Studio's native `/api/v1/chat` endpoint.
    fn v1_option(&self, wanted: Reasoning) -> Option<&'static str> {
        match wanted {
            Reasoning::Off if self.has("off") => Some("off"),
            Reasoning::Off | Reasoning::Low if self.has("low") => Some("low"),
            Reasoning::High if self.has("high") => Some("high"),
            Reasoning::Low | Reasoning::High if self.has("on") => Some("on"),
            _ => None,
        }
    }

    /// The `reasoning_effort` to send, or none when the model has nothing that matches the wish.
    fn effort(&self, wanted: Reasoning) -> Option<&'static str> {
        match wanted {
            Reasoning::Off if self.has("off") => Some("none"),
            // The least it can do
            Reasoning::Off | Reasoning::Low if self.has("low") => Some("low"),
            Reasoning::High if self.has("high") => Some("high"),
            // Only on or off: "on" is the default for nearly all of them
            Reasoning::Low | Reasoning::High
                if self.has("on") && self.default.as_deref() == Some("off") =>
            {
                Some("medium")
            }
            _ => None,
        }
    }
}

impl ThinkTagParser {
    fn new(assumed: bool) -> Self {
        Self {
            state: ThinkState::Start { assumed },
            pending: String::new(),
            close_tag: DEFAULT_CLOSE_TAG,
        }
    }

    /// LM Studio already sends reasoning in its own field, so the text field is all answer.
    fn on_native_reasoning(&mut self) {
        if self.state != ThinkState::Thinking {
            self.state = ThinkState::Answer;
        }
    }

    /// True when everything so far was taken for reasoning without any tag to prove it.
    fn unconfirmed(&self) -> bool {
        matches!(
            self.state,
            ThinkState::Start { assumed: true } | ThinkState::Assumed
        )
    }

    /// Feeds a text delta and returns `(is_thought, chunk)` slices ready to emit.
    fn push(&mut self, delta: &str) -> Vec<(bool, String)> {
        self.pending.push_str(delta);
        let mut out = Vec::new();

        while !self.pending.is_empty() {
            match self.state {
                ThinkState::Start { assumed } => {
                    let body = self.pending.trim_start();
                    if let Some(&(open, close)) =
                        TAG_PAIRS.iter().find(|&&(open, _)| body.starts_with(open))
                    {
                        let at = self.pending.len() - body.len();
                        self.pending.drain(..at + open.len());
                        self.close_tag = close;
                        self.state = ThinkState::Thinking;
                    } else if TAG_PAIRS.iter().any(|&(open, _)| open.starts_with(body)) {
                        // Whitespace or partial opening tag: wait for the rest
                        break;
                    } else if assumed {
                        self.state = ThinkState::Assumed;
                    } else {
                        self.state = ThinkState::Answer;
                    }
                }
                ThinkState::Assumed | ThinkState::Thinking => {
                    let close_match = if self.state == ThinkState::Thinking {
                        self.pending
                            .find(self.close_tag)
                            .map(|at| (at, self.close_tag.len()))
                    } else {
                        TAG_PAIRS
                            .iter()
                            .filter_map(|&(_, close)| {
                                self.pending.find(close).map(|at| (at, close.len()))
                            })
                            .min_by_key(|&(at, _)| at)
                    };
                    if let Some((at, len)) = close_match {
                        let thought = self.pending[..at].to_string();
                        self.pending.drain(..at + len);
                        if !thought.is_empty() {
                            out.push((true, thought));
                        }
                        self.state = ThinkState::Answer;
                    } else {
                        let keep = if self.state == ThinkState::Thinking {
                            trailing_tag_prefix_len(&self.pending, self.close_tag)
                        } else {
                            TAG_PAIRS
                                .iter()
                                .map(|&(_, close)| trailing_tag_prefix_len(&self.pending, close))
                                .max()
                                .unwrap_or(0)
                        };
                        let ready = self.pending.len() - keep;
                        if ready > 0 {
                            out.push((true, self.pending.drain(..ready).collect()));
                        }
                        break;
                    }
                }
                ThinkState::Answer => {
                    out.push((false, std::mem::take(&mut self.pending)));
                }
            }
        }
        out
    }

    fn flush(&mut self) -> Option<(bool, String)> {
        if self.pending.is_empty() {
            return None;
        }
        let is_thought = !matches!(
            self.state,
            ThinkState::Answer | ThinkState::Start { assumed: false }
        );
        Some((is_thought, std::mem::take(&mut self.pending)))
    }
}

fn model_starts_in_think(model_id: &str) -> bool {
    let lower = model_id.to_lowercase();
    lower.contains("deepseek-r1")
        || lower.contains("r1-distill")
        || lower.contains("qwq")
        || lower.contains("-thinking")
        || lower.contains("thinking-")
}

/// Length of the longest start of `tag` that `s` ends with.
fn trailing_tag_prefix_len(s: &str, tag: &str) -> usize {
    (1..tag.len())
        .rev()
        .find(|len| s.ends_with(&tag[..*len]))
        .unwrap_or(0)
}

fn extract_error_detail(body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<Value>(body) {
        if let Some(msg) = val
            .pointer("/error/message")
            .or_else(|| val.get("error"))
            .or_else(|| val.get("message"))
            .and_then(Value::as_str)
        {
            if !msg.trim().is_empty() {
                return msg.trim().to_string();
            }
        }
    }
    let trimmed = body.trim();
    if trimmed.chars().count() > 260 {
        let truncated: String = trimmed.chars().take(260).collect();
        format!("{truncated}…")
    } else {
        trimmed.to_string()
    }
}

#[async_trait]
impl InferenceProvider for LmStudioProvider {
    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let url = format!("{}/api/v1/models", self.base_url);
        let resp = self
            .client
            .get(&url)
            .timeout(LIST_MODELS_TIMEOUT)
            .send()
            .await
            .with_context(|| format!("LM Studio isn't answering at {}", self.base_url))?;
        if !resp.status().is_success() {
            return Err(anyhow!(refusal(resp.status(), &self.base_url)));
        }
        let body: Value = resp.json().await.map_err(|_| list_changed("it isn't JSON"))?;
        let listed = body
            .get("models")
            .and_then(Value::as_array)
            .ok_or_else(|| list_changed("`models` is missing"))?;

        let mut out = Vec::new();
        for item in listed {
            let id = item
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| list_changed("a model has no `key`"))?
                .to_string();
            let missing = |field: &str| list_changed(&format!("`{field}` is missing for {id}"));
            // Embedding models and the like can't chat
            match item.get("type").and_then(Value::as_str) {
                Some("llm") => {}
                Some(_) => continue,
                None => return Err(missing("type")),
            }
            let size_bytes = item
                .get("size_bytes")
                .and_then(Value::as_u64)
                .filter(|bytes| *bytes > 0)
                .ok_or_else(|| missing("size_bytes"))?;
            let size_gb = ((size_bytes as f64 / (1024.0 * 1024.0 * 1024.0)) * 10.0).round() / 10.0;

            let display_name = item
                .get("display_name")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| Self::clean_display_name(&id));

            let architecture = item
                .get("architecture")
                .and_then(Value::as_str)
                .unwrap_or("transformer")
                .to_string();

            let quantization = item
                .get("quantization")
                .and_then(|q| q.get("name").or(Some(q)))
                .and_then(Value::as_str)
                .unwrap_or("MLX")
                .to_string();

            let format = item
                .get("format")
                .and_then(Value::as_str)
                .unwrap_or("mlx")
                .to_string();

            let max_context_length = item
                .get("max_context_length")
                .and_then(Value::as_u64)
                .unwrap_or(32768) as u32;

            let loaded_instances = item
                .get("loaded_instances")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            let is_loaded = !loaded_instances.is_empty();
            let instance_ids: Vec<String> = loaded_instances
                .iter()
                .filter_map(|copy| copy.get("id")?.as_str())
                .map(ToString::to_string)
                .collect();

            let loaded_with = |setting: &str| {
                loaded_instances
                    .first()
                    .and_then(|copy| copy.get("config")?.get(setting)?.as_u64())
                    .unwrap_or(0) as u32
            };
            let active_context_length = loaded_with("context_length");
            let parallel_jobs = loaded_with("parallel");

            let reasoning = ReasoningSupport::parse(item);
            let supports_reasoning = reasoning.supported || model_starts_in_think(&id);
            let reasoning_options = reasoning.options.clone();
            if let Ok(mut known) = self.reasoning.lock() {
                known.insert(id.clone(), reasoning);
            }
            let params_string = item.get("params_string").and_then(Value::as_str);
            // Only MLX models come with a config file
            let layout = if format.eq_ignore_ascii_case("mlx") {
                self.layout_of(&id, size_bytes).await
            } else {
                None
            };
            let supports_tools = item
                .pointer("/capabilities/trained_for_tool_use")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let family = Self::infer_family(&id, &architecture);

            out.push(
                ModelInfo {
                    id,
                    display_name,
                    family,
                    architecture,
                    quantization,
                    format,
                    size_gb,
                    loaded_vram_gb: size_gb * loaded_instances.len() as f64,
                    max_context_length,
                    active_context_length,
                    reported_context_length: 0,
                    state: if is_loaded {
                        ModelState::Loaded
                    } else {
                        ModelState::Unloaded
                    },
                    load_progress_pct: if is_loaded { 100.0 } else { 0.0 },
                    avg_tok_per_sec: 0.0,
                    avg_ttft_ms: 0,
                    total_runs: 0,
                    ttft_history_ms: Vec::new(),
                    tok_history: Vec::new(),
                    supports_tools,
                    supports_reasoning,
                    reasoning_options,
                    instance_ids,
                    kv_bytes_per_token: 0,
                    kv_fixed_bytes: 0,
                    parallel_jobs,
                    read_bytes_per_token: 0,
                    pile_bytes_per_token: 0,
                    layout_known: false,
                    work_bytes: 0,
                    active_param_ratio: 1.0,
                }
                .with_sizing(params_string)
                .with_layout(layout),
            );
        }

        Ok(out)
    }

    async fn load_model(&self, model_id: &str, context_length: u32) -> Result<ProgressStream> {
        let (tx, rx) = mpsc::channel(16);
        let url = format!("{}/api/v1/models/load", self.base_url);
        let client = self.client.clone();
        let id = model_id.to_string();

        tokio::spawn(async move {
            if tx
                .send(LoadProgressUpdate {
                    model_id: id.clone(),
                    pct: 0.0, // LM Studio doesn't report how far a load is
                    done: false,
                    failed: false,
                    error: None,
                    context_length: None,
                    instance_id: None,
                })
                .await
                .is_err()
            {
                return;
            }

            let rich_payload = json!({
                "model": id,
                "context_length": context_length,
                // LM Studio may load with less than was asked for
                "echo_load_config": true,
                "flash_attention": true,
                "offload_kv_cache_to_gpu": true,
            });
            let base_payload = json!({
                "model": id,
                "context_length": context_length,
                "echo_load_config": true,
            });

            let sent = client
                .post(&url)
                .timeout(LOAD_MODEL_TIMEOUT)
                .json(&rich_payload)
                .send()
                .await;
            let sent = match sent {
                Ok(resp) if resp.status().is_client_error() => {
                    client
                        .post(&url)
                        .timeout(LOAD_MODEL_TIMEOUT)
                        .json(&base_payload)
                        .send()
                        .await
                }
                other => other,
            };

            match sent {
                Ok(resp) if resp.status().is_success() => {
                    let body: Value = resp.json().await.unwrap_or_default();
                    let _ = tx
                        .send(LoadProgressUpdate {
                            model_id: id,
                            pct: 100.0,
                            done: true,
                            failed: false,
                            error: None,
                            context_length: body
                                .pointer("/load_config/context_length")
                                .and_then(Value::as_u64)
                                .map(|n| n as u32),
                            instance_id: body["instance_id"].as_str().map(ToString::to_string),
                        })
                        .await;
                }
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    let detail = extract_error_detail(&body);
                    let msg = format!("LM Studio load failed (HTTP {status}): {detail}");
                    tracing::error!("{msg}");
                    let _ = tx
                        .send(LoadProgressUpdate {
                            model_id: id,
                            pct: 0.0,
                            done: true,
                            failed: true,
                            error: Some(msg),
                            context_length: None,
                            instance_id: None,
                        })
                        .await;
                }
                Err(err) => {
                    let msg = format!("LM Studio load request failed: {err}");
                    tracing::error!("{msg}");
                    let _ = tx
                        .send(LoadProgressUpdate {
                            model_id: id,
                            pct: 0.0,
                            done: true,
                            failed: true,
                            error: Some(msg),
                            context_length: None,
                            instance_id: None,
                        })
                        .await;
                }
            }
        });

        Ok(rx)
    }

    async fn unload_model(&self, model_id: &str) -> Result<()> {
        let models = self.list_models().await.unwrap_or_default();
        let mut copies = models
            .into_iter()
            .find(|m| m.id == model_id)
            .map(|m| m.instance_ids)
            .unwrap_or_default();
        if copies.is_empty() {
            copies.push(model_id.to_string());
        }
        // One that can't be unloaded is no reason to keep the others
        let mut result = Ok(());
        for id in copies {
            result = result.and(self.unload_instance(&id).await);
        }
        result
    }

    async fn stream_chat(&self, req: ChatStreamRequest) -> Result<StreamBlockReceiver> {
        let (tx, rx) = mpsc::channel(128);
        let client = self.client.clone();
        let base_url = self.base_url.clone();
        let first_token_timeout = self.first_token_timeout;
        let idle_timeout = self.idle_timeout;
        let starts_in_think = self.starts_in_think(&req.model_id);
        let support = self.reasoning_support(&req.model_id);
        let mut effort = req.reasoning.and_then(|wanted| support.effort(wanted));
        let v1_reasoning = req.reasoning.and_then(|wanted| support.v1_option(wanted));
        let raw_instructions = req.instructions.clone();
        let latest_user_input = req
            .messages
            .last()
            .filter(|m| m.role == "user")
            .map(|m| m.content.clone());
        // Use `/api/v1/chat` strictly for single-turn requests (Turn 1 & delegated MCP tasks) with
        // `store: false`: gives real `prompt_processing.progress` while keeping GLASSROOM's
        // trimmed/edited `messages` history as the single source of truth on multi-turn chats.
        let can_try_v1_chat = latest_user_input.is_some() && req.messages.len() == 1;

        let mut messages = req.messages;
        if let (Some(text), Some(first)) = (&req.instructions, messages.first_mut()) {
            // Not a system message: some chat templates refuse those
            first.content = format!("{text}\n\n{}", first.content);
        }

        let broken_off = Arc::clone(&self.broken_off);
        tokio::spawn(async move {
            // Another answer may be broken off during the pause, so it counts from the latest one
            loop {
                let last = broken_off.lock().ok().and_then(|all| all.get(&req.model_id).copied());
                let pause = last.map_or(Duration::ZERO, |at| {
                    PAUSE_AFTER_BREAKING_OFF.saturating_sub(at.elapsed())
                });
                if pause.is_zero() {
                    break;
                }
                tokio::select! {
                    _ = tx.closed() => return,
                    _ = tokio::time::sleep(pause) => {}
                }
            }
            let model_id = req.model_id.clone();
            // Set once LM Studio has said its last word, so nothing is broken off any more
            let over = AtomicBool::new(false);
            let work = async {
            // Prefer LM Studio's native `/api/v1/chat` SSE for single-turn requests (Turn 1 &
            // delegated MCP tasks): gives real `prompt_processing.progress` and native `reasoning.delta`.
            // Transparently falls back to `/v1/chat/completions` on 404/405.
            if can_try_v1_chat {
                if let Some(input_text) = latest_user_input.as_deref() {
                    let v1_url = format!("{base_url}/api/v1/chat");
                    let mut v1_payload = json!({
                        "model": req.model_id,
                        "input": input_text,
                        "stream": true,
                        "store": false,
                        "repeat_penalty": 1.0,
                    });
                    if let Some(sys) = raw_instructions.as_deref() {
                        v1_payload["system_prompt"] = json!(sys);
                    }
                    if let Some(opt) = v1_reasoning {
                        v1_payload["reasoning"] = json!(opt);
                    }
                    if let Some(most) = req.max_tokens {
                        v1_payload["max_output_tokens"] = json!(most);
                    }

                    let v1_sent = tokio::time::timeout(
                        first_token_timeout,
                        client.post(&v1_url).json(&v1_payload).send(),
                    )
                    .await;

                    if let Ok(Ok(resp)) = v1_sent {
                        if resp.status().is_success() {
                            let started = Instant::now();
                            let mut ttft_ms: Option<u32> = None;
                            let mut delta_chunks: u32 = 0;
                            let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
                            let mut think_parser = ThinkTagParser::new(starts_in_think);
                            let mut current_event = String::new();
                            let mut saw_end = false;
                            let mut end_stats: Option<RunStats> = None;
                            let mut byte_stream = resp.bytes_stream();

                            loop {
                                let active_timeout = if ttft_ms.is_some() {
                                    idle_timeout
                                } else {
                                    first_token_timeout
                                };
                                let next_chunk = match tokio::time::timeout(
                                    active_timeout,
                                    byte_stream.next(),
                                )
                                .await
                                {
                                    Ok(Some(res)) => res,
                                    Ok(None) => {
                                        over.store(true, Ordering::Relaxed);
                                        break;
                                    }
                                    Err(_) => {
                                        let when = if ttft_ms.is_some() {
                                            "in the middle of the answer"
                                        } else {
                                            "before the answer began"
                                        };
                                        let _ = tx
                                            .send(StreamBlock::Error(format!(
                                                "LM Studio stopped answering {when}: nothing came for {} seconds. Try again; if that doesn't help, restart LM Studio.",
                                                active_timeout.as_secs()
                                            )))
                                            .await;
                                        return;
                                    }
                                };

                                let bytes = match next_chunk {
                                    Ok(b) => b,
                                    Err(err) => {
                                        tracing::warn!("LM Studio broke off /api/v1/chat stream: {err}");
                                        let _ = tx
                                            .send(StreamBlock::Error(
                                                "LM Studio broke off the answer. Try again.".into(),
                                            ))
                                            .await;
                                        return;
                                    }
                                };
                                raw_buf.extend_from_slice(&bytes);

                                while let Some(nl_pos) = raw_buf.iter().position(|&b| b == b'\n') {
                                    let line_bytes: Vec<u8> = raw_buf.drain(..=nl_pos).collect();
                                    let line = String::from_utf8_lossy(&line_bytes).trim().to_string();
                                    if line.is_empty() {
                                        current_event.clear();
                                        continue;
                                    }
                                    if let Some(ev) = line.strip_prefix("event:") {
                                        current_event = ev.trim().to_string();
                                        continue;
                                    }
                                    let Some(data) = line.strip_prefix("data:") else {
                                        continue;
                                    };
                                    let data = data.trim();
                                    let Ok(val) = serde_json::from_str::<Value>(data) else {
                                        continue;
                                    };
                                    let ev_type = val
                                        .get("type")
                                        .and_then(Value::as_str)
                                        .unwrap_or(current_event.as_str());

                                    match ev_type {
                                        "model_load.progress" => {
                                            if let Some(p) = val.get("progress").and_then(Value::as_f64) {
                                                let pct = (p * 100.0).clamp(0.0, 100.0) as f32;
                                                let _ = tx
                                                    .send(StreamBlock::LoadProgress {
                                                        pct,
                                                        model_id: model_id.clone(),
                                                    })
                                                    .await;
                                            }
                                        }
                                        "prompt_processing.progress" => {
                                            if let Some(p) = val.get("progress").and_then(Value::as_f64) {
                                                let pct = (p * 100.0).clamp(0.0, 100.0) as f32;
                                                let _ = tx
                                                    .send(StreamBlock::PromptEval {
                                                        pct,
                                                        expected_ms: None,
                                                    })
                                                    .await;
                                            }
                                        }
                                        "reasoning.delta" => {
                                            if let Some(c) = val.get("content").and_then(Value::as_str) {
                                                if !c.is_empty() {
                                                    think_parser.on_native_reasoning();
                                                    ttft_ms.get_or_insert(
                                                        started.elapsed().as_millis() as u32,
                                                    );
                                                    delta_chunks += 1;
                                                    if tx
                                                        .send(StreamBlock::ThoughtDelta(c.to_string()))
                                                        .await
                                                        .is_err()
                                                    {
                                                        return;
                                                    }
                                                }
                                            }
                                        }
                                        "message.delta" => {
                                            if let Some(c) = val.get("content").and_then(Value::as_str) {
                                                if !c.is_empty() {
                                                    ttft_ms.get_or_insert(
                                                        started.elapsed().as_millis() as u32,
                                                    );
                                                    delta_chunks += 1;
                                                    for (is_thought, piece) in think_parser.push(c) {
                                                        let blk = if is_thought {
                                                            StreamBlock::ThoughtDelta(piece)
                                                        } else {
                                                            StreamBlock::TextDelta(piece)
                                                        };
                                                        if tx.send(blk).await.is_err() {
                                                            return;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        "chat.end" => {
                                            over.store(true, Ordering::Relaxed);
                                            saw_end = true;
                                            let result = val.get("result").unwrap_or(&val);
                                            let stats = result.get("stats").unwrap_or(&Value::Null);
                                            let total_ms = started.elapsed().as_millis() as u64;
                                            let ttft = stats
                                                .get("time_to_first_token_seconds")
                                                .and_then(Value::as_f64)
                                                .map(|s| (s * 1000.0).round() as u32)
                                                .or(ttft_ms)
                                                .unwrap_or(total_ms as u32);
                                            let prompt_tokens = stats
                                                .get("input_tokens")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0)
                                                as u32;
                                            let output_tokens = stats
                                                .get("total_output_tokens")
                                                .and_then(Value::as_u64)
                                                .map(|n| n as u32)
                                                .unwrap_or(delta_chunks);
                                            let tps = stats
                                                .get("tokens_per_second")
                                                .and_then(Value::as_f64)
                                                .map(|v| v as f32)
                                                .unwrap_or_else(|| {
                                                    let decode_ms = total_ms
                                                        .saturating_sub(ttft as u64)
                                                        .max(50);
                                                    (output_tokens as f32)
                                                        / (decode_ms as f32 / 1000.0)
                                                });
                                            let response_id = result
                                                .get("response_id")
                                                .and_then(Value::as_str)
                                                .map(ToString::to_string);
                                            let stop = result
                                                .get("stop_reason")
                                                .and_then(Value::as_str)
                                                .unwrap_or("");
                                            let truncated =
                                                stop == "length" || stop == "max_tokens";
                                            end_stats = Some(RunStats {
                                                tok_per_sec: (tps * 10.0).round() / 10.0,
                                                ttft_ms: ttft,
                                                prompt_tokens,
                                                output_tokens,
                                                total_ms,
                                                response_id,
                                                truncated,
                                            });
                                        }
                                        "error" => {
                                            over.store(true, Ordering::Relaxed);
                                            let detail = extract_error_detail(&val.to_string());
                                            let _ = tx
                                                .send(StreamBlock::Error(format!(
                                                    "LM Studio stream error: {detail}"
                                                )))
                                                .await;
                                            return;
                                        }
                                        _ => {}
                                    }
                                }
                            }

                            if let Some((is_thought, rest)) = think_parser.flush() {
                                let blk = if is_thought {
                                    StreamBlock::ThoughtDelta(rest)
                                } else {
                                    StreamBlock::TextDelta(rest)
                                };
                                if tx.send(blk).await.is_err() {
                                    return;
                                }
                            }

                            let ran_out = end_stats.as_ref().is_some_and(|s| s.truncated);
                            let problem = if !saw_end {
                                Some("LM Studio closed the stream unexpectedly before completion")
                            } else if delta_chunks == 0 && ran_out {
                                Some("The prompt filled the model's whole context, leaving no room for an answer")
                            } else if delta_chunks == 0 {
                                Some("LM Studio returned an empty reply")
                            } else {
                                None
                            };
                            if let Some(msg) = problem {
                                let _ = tx.send(StreamBlock::Error(msg.to_string())).await;
                                return;
                            }
                            if think_parser.unconfirmed() && !ran_out {
                                let _ = tx.send(StreamBlock::ReasoningWasAnswer).await;
                            }
                            let stats = end_stats.unwrap_or_else(|| {
                                let total_ms = started.elapsed().as_millis() as u64;
                                let ttft = ttft_ms.unwrap_or(total_ms as u32);
                                let decode_ms = total_ms.saturating_sub(ttft as u64).max(50);
                                let tps = (delta_chunks as f32) / (decode_ms as f32 / 1000.0);
                                RunStats {
                                    tok_per_sec: (tps * 10.0).round() / 10.0,
                                    ttft_ms: ttft,
                                    prompt_tokens: 0,
                                    output_tokens: delta_chunks,
                                    total_ms,
                                    response_id: None,
                                    truncated: false,
                                }
                            });
                            let _ = tx.send(StreamBlock::RunStats(stats)).await;
                            return;
                        } else if resp.status() == reqwest::StatusCode::NOT_FOUND
                            || resp.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED
                        {
                            tracing::debug!(
                                "LM Studio /api/v1/chat returned {} — falling back to /v1/chat/completions",
                                resp.status()
                            );
                        } else {
                            // Non-fallback error (e.g. 500 or bad model) — fall through to /v1/chat/completions
                            // only if 404/405; otherwise report the real error directly.
                            over.store(true, Ordering::Relaxed);
                            let status = resp.status();
                            let body = resp.text().await.unwrap_or_default();
                            let detail = extract_error_detail(&body);
                            let msg = if detail.is_empty() {
                                format!("LM Studio returned HTTP {status}")
                            } else {
                                format!("LM Studio returned HTTP {status}: {detail}")
                            };
                            let _ = tx.send(StreamBlock::Error(msg)).await;
                            return;
                        }
                    }
                }
            }

            let started = Instant::now();
            let mut ttft_ms: Option<u32> = None;
            let mut delta_chunk_count: u32 = 0;
            let mut reported_prompt_tokens: Option<u32> = None;
            let mut reported_output_tokens: Option<u32> = None;
            let mut finish_reason: Option<String> = None;
            let mut saw_done = false;
            let mut stream_errored = false;

            let url = format!("{base_url}/v1/chat/completions");
            let mut payload = json!({
                "model": req.model_id,
                "messages": messages,
                "stream": true,
                "stream_options": { "include_usage": true },
                // Off. A penalty for repeating drops digits and parts of paths from copied text
                "repeat_penalty": 1.0,
            });
            if let Some(most) = req.max_tokens {
                payload["max_tokens"] = json!(most);
            }

            let sent = loop {
                if let Some(effort) = effort {
                    payload["reasoning_effort"] = json!(effort);
                }
                let sent = tokio::time::timeout(
                    first_token_timeout,
                    client.post(&url).json(&payload).send(),
                )
                .await;
                // Which efforts a model takes isn't documented, so ask again without one
                let refused = matches!(&sent, Ok(Ok(r)) if r.status().is_client_error());
                if !(refused && effort.take().is_some()) {
                    break sent;
                }
                tracing::warn!("LM Studio refused the reasoning setting; using the default");
                if let Some(fields) = payload.as_object_mut() {
                    fields.remove("reasoning_effort");
                }
            };
            let resp = match sent {
                Ok(Ok(r)) if r.status().is_success() => r,
                Ok(Ok(r)) => {
                    over.store(true, Ordering::Relaxed);
                    let status = r.status();
                    let body = r.text().await.unwrap_or_default();
                    let detail = extract_error_detail(&body);
                    let msg = if detail.is_empty() {
                        format!("LM Studio returned HTTP {status}")
                    } else {
                        format!("LM Studio returned HTTP {status}: {detail}")
                    };
                    let _ = tx.send(StreamBlock::Error(msg)).await;
                    return;
                }
                Ok(Err(err)) => {
                    over.store(true, Ordering::Relaxed);
                    let _ = tx
                        .send(StreamBlock::Error(format!("LM Studio unreachable: {err}")))
                        .await;
                    return;
                }
                Err(_) => {
                    let _ = tx
                        .send(StreamBlock::Error(format!(
                            "LM Studio didn't answer within {} seconds. Try again; if that doesn't help, restart LM Studio.",
                            first_token_timeout.as_secs()
                        )))
                        .await;
                    return;
                }
            };

            let mut byte_stream = resp.bytes_stream();
            // Buffer raw bytes and split strictly on b'\n' so multi-byte UTF-8 characters split across TCP chunks never corrupt
            let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
            let mut think_parser = ThinkTagParser::new(starts_in_think);

            loop {
                // Switch from generous 10m prefill timeout to 60s between-chunk timeout only after the first actual token arrives
                let active_timeout = if ttft_ms.is_some() {
                    idle_timeout
                } else {
                    first_token_timeout
                };
                let next_chunk =
                    match tokio::time::timeout(active_timeout, byte_stream.next()).await {
                        Ok(Some(res)) => res,
                        Ok(None) => {
                            over.store(true, Ordering::Relaxed);
                            break;
                        }
                        Err(_) => {
                            stream_errored = true;
                            let when = if ttft_ms.is_some() {
                                "in the middle of the answer"
                            } else {
                                "before the answer began"
                            };
                            let _ = tx
                                .send(StreamBlock::Error(format!(
                                    "LM Studio stopped answering {when}: nothing came for {} seconds. Try again; if that doesn't help, restart LM Studio.",
                                    active_timeout.as_secs()
                                )))
                                .await;
                            break;
                        }
                    };

                let bytes = match next_chunk {
                    Ok(b) => b,
                    Err(err) => {
                        stream_errored = true;
                        tracing::warn!("LM Studio broke off an answer: {err}");
                        let _ = tx
                            .send(StreamBlock::Error("LM Studio broke off the answer. Try again.".into()))
                            .await;
                        break;
                    }
                };

                raw_buf.extend_from_slice(&bytes);

                while let Some(nl_pos) = raw_buf.iter().position(|&b| b == b'\n') {
                    let line_bytes: Vec<u8> = raw_buf.drain(..=nl_pos).collect();
                    let line_str = String::from_utf8_lossy(&line_bytes);
                    let line = line_str.trim();

                    let Some(data) = line.strip_prefix("data:") else {
                        continue;
                    };
                    let data = data.trim();
                    if data.is_empty() {
                        continue;
                    }
                    if data == "[DONE]" {
                        over.store(true, Ordering::Relaxed);
                        saw_done = true;
                        continue;
                    }

                    let Ok(val) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };

                    // Surface SSE error frames returned inline by LM Studio / OpenAI-compatible servers
                    if let Some(err_val) = val.get("error") {
                        if !err_val.is_null() {
                            let detail = extract_error_detail(&val.to_string());
                            let _ = tx
                                .send(StreamBlock::Error(format!(
                                    "LM Studio stream error: {detail}"
                                )))
                                .await;
                            return;
                        }
                    }

                    // Capture real prompt & completion usage counts when include_usage emits the usage frame
                    if let Some(usage) = val.get("usage").filter(|u| u.is_object()) {
                        if let Some(pt) = usage.get("prompt_tokens").and_then(Value::as_u64) {
                            reported_prompt_tokens = Some(pt as u32);
                        }
                        if let Some(ct) = usage.get("completion_tokens").and_then(Value::as_u64) {
                            reported_output_tokens = Some(ct as u32);
                        }
                    }

                    if let Some(fr) = val
                        .pointer("/choices/0/finish_reason")
                        .and_then(Value::as_str)
                    {
                        finish_reason = Some(fr.to_string());
                    }

                    let delta = val
                        .pointer("/choices/0/delta")
                        .cloned()
                        .unwrap_or(Value::Null);

                    if let Some(reasoning) = delta
                        .get("reasoning_content")
                        .or_else(|| delta.get("reasoning"))
                        .and_then(Value::as_str)
                    {
                        if !reasoning.is_empty() {
                            think_parser.on_native_reasoning();
                            ttft_ms.get_or_insert(started.elapsed().as_millis() as u32);
                            delta_chunk_count += 1;
                            if tx
                                .send(StreamBlock::ThoughtDelta(reasoning.to_string()))
                                .await
                                .is_err()
                            {
                                // Receiver dropped (user cancelled / deleted chat) — drop HTTP stream immediately!
                                return;
                            }
                        }
                    }

                    if let Some(content) = delta.get("content").and_then(Value::as_str) {
                        if !content.is_empty() {
                            ttft_ms.get_or_insert(started.elapsed().as_millis() as u32);
                            delta_chunk_count += 1;
                            for (is_thought, piece) in think_parser.push(content) {
                                let blk = if is_thought {
                                    StreamBlock::ThoughtDelta(piece)
                                } else {
                                    StreamBlock::TextDelta(piece)
                                };
                                if tx.send(blk).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            }

            if !stream_errored {
                if let Some((is_thought, rest)) = think_parser.flush() {
                    let blk = if is_thought {
                        StreamBlock::ThoughtDelta(rest)
                    } else {
                        StreamBlock::TextDelta(rest)
                    };
                    if tx.send(blk).await.is_err() {
                        return;
                    }
                }

                let ran_out = finish_reason.as_deref() == Some("length");
                // Without [DONE] or a finish reason the connection broke; without output there is no answer
                let problem = if delta_chunk_count == 0 && ran_out {
                    Some("The prompt filled the model's whole context, leaving no room for an answer")
                } else if delta_chunk_count == 0 {
                    Some("LM Studio returned an empty reply")
                } else if !saw_done && finish_reason.is_none() {
                    Some("LM Studio closed the stream unexpectedly before completion")
                } else {
                    None
                };
                if let Some(msg) = problem {
                    let _ = tx.send(StreamBlock::Error(msg.to_string())).await;
                    return;
                }
                // The model answered straight away instead of reasoning first
                if think_parser.unconfirmed() && !ran_out {
                    let _ = tx.send(StreamBlock::ReasoningWasAnswer).await;
                }

                let total_ms = started.elapsed().as_millis() as u64;
                let ttft = ttft_ms.unwrap_or(total_ms as u32);
                let out_tokens = reported_output_tokens.unwrap_or(delta_chunk_count);
                let prompt_tokens = reported_prompt_tokens.unwrap_or(0);
                // Measure true decode throughput: tokens / (total_time - prefill_ttft)
                let decode_ms = total_ms.saturating_sub(ttft as u64).max(50);
                let tps = (out_tokens as f32) / (decode_ms as f32 / 1000.0);

                let _ = tx
                    .send(StreamBlock::RunStats(RunStats {
                        tok_per_sec: (tps * 10.0).round() / 10.0,
                        ttft_ms: ttft,
                        prompt_tokens,
                        output_tokens: out_tokens,
                        total_ms,
                        response_id: None,
                        truncated: ran_out,
                    }))
                    .await;
            }
            };
            // Stop drops the receiver. Dropping the request too closes the connection, which is
            // the only way to tell LM Studio to stop, even while it is still reading the prompt.
            tokio::select! {
                _ = tx.closed() => {}
                _ = work => {}
            }
            if !over.load(Ordering::Relaxed) {
                if let Ok(mut all) = broken_off.lock() {
                    all.insert(model_id, Instant::now());
                }
            }
        });

        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(starts_in_think: bool, deltas: &[&str]) -> (String, String) {
        let mut p = ThinkTagParser::new(starts_in_think);
        let (mut thought, mut text) = (String::new(), String::new());
        let mut add = |(is_thought, s): (bool, String)| {
            if is_thought {
                thought.push_str(&s)
            } else {
                text.push_str(&s)
            }
        };
        for d in deltas {
            p.push(d).into_iter().for_each(&mut add);
        }
        p.flush().into_iter().for_each(&mut add);
        (thought, text)
    }

    #[test]
    fn closing_tag_only_is_reasoning_when_the_prompt_opened_it() {
        let (thought, text) = run(true, &["Let me", " see.</th", "ink>Paris"]);
        assert_eq!((thought.as_str(), text.as_str()), ("Let me see.", "Paris"));
    }

    #[test]
    fn an_explicit_opening_tag_is_not_shown_as_reasoning() {
        let (thought, text) = run(true, &["<th", "ink>\nhm</think>", "Paris"]);
        assert_eq!((thought.trim(), text.as_str()), ("hm", "Paris"));
    }

    #[test]
    fn tags_inside_an_answer_are_text() {
        let answer = ["The parser looks for ", "`<think>`", " and `</think>`. Bug 1."];
        assert_eq!(run(false, &answer), (String::new(), answer.concat()));
        // The same after real reasoning
        let (thought, text) = run(false, &["<think>hm</think>", "Use `<think>`."]);
        assert_eq!((thought.as_str(), text.as_str()), ("hm", "Use `<think>`."));
        // And when LM Studio separates reasoning itself
        let mut p = ThinkTagParser::new(true);
        p.on_native_reasoning();
        assert_eq!(p.push("<think> is a tag"), [(false, "<think> is a tag".to_string())]);
    }

    #[test]
    fn a_direct_answer_from_a_reasoning_model_is_flagged() {
        let mut p = ThinkTagParser::new(true);
        p.push("Paris is the capital.");
        assert!(p.unconfirmed());
        p.push(" Sure.</think>Paris");
        assert!(!p.unconfirmed());
    }

    #[test]
    fn reasoning_capability_accepts_the_object_and_the_bool() {
        let on =
            json!({"capabilities": {"reasoning": {"allowed_options": ["on"], "default": "on"}}});
        let both = json!({"capabilities": {"reasoning": {"allowed_options": ["off", "on"], "default": "on"}}});
        let flag = json!({"capabilities": {"reasoning": true}});
        let parse = |v: &Value| {
            let s = ReasoningSupport::parse(v);
            (s.supported, s.always_on())
        };
        assert_eq!(parse(&on), (true, true));
        assert_eq!(parse(&both), (true, false));
        assert_eq!(parse(&flag), (true, false));
        assert_eq!(parse(&json!({})), (false, false));
    }

    #[test]
    fn reasoning_settings_are_only_sent_when_the_model_lists_them() {
        use Reasoning::*;
        let model = |options: &[&str], default: &str| {
            ReasoningSupport::parse(&json!({"capabilities": {"reasoning": {
                "allowed_options": options, "default": default}}}))
        };
        let efforts = |m: ReasoningSupport| [Off, Low, High].map(|r| m.effort(r));
        assert_eq!(efforts(model(&["off", "on"], "on")), [Some("none"), None, None]);
        assert_eq!(
            efforts(model(&["off", "on"], "off")),
            [Some("none"), Some("medium"), Some("medium")]
        );
        assert_eq!(
            efforts(model(&["low", "medium", "high"], "medium")),
            [Some("low"), Some("low"), Some("high")]
        );
        assert_eq!(efforts(model(&["on"], "on")), [None, None, None]);
        assert_eq!(efforts(ReasoningSupport::default()), [None, None, None]);
    }
}
