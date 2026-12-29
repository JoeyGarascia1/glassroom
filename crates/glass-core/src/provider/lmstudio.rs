use super::answer::{Address, Asking};
use super::layout;
use super::{
    ChatStreamRequest, InferenceProvider, LoadProgressUpdate, ModelFamily, ModelInfo, ModelState,
    ProgressStream, Reasoning, StreamBlockReceiver,
};
use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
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
    files: Mutex<HashMap<(String, u64), Option<layout::Installed>>>,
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
            files: Mutex::new(HashMap::new()),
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

    /// Reads a model's files once, and again when its weights are others.
    async fn files_of(&self, key: &str, size_bytes: u64) -> Option<layout::Installed> {
        let wanted = (key.to_string(), size_bytes);
        let known = self.files.lock().ok()?.get(&wanted).cloned();
        let key = key.to_string();
        let found = tokio::task::spawn_blocking(move || match known {
            Some(None) => None,
            Some(Some(files)) if files.is_current() => Some(files),
            _ => {
                let found = layout::Installed::find(&key, size_bytes);
                match found.as_ref().and_then(|files| files.layout) {
                    Some(l) => tracing::info!("{key} needs {} bytes of context memory per token", l.bytes_per_token),
                    None => tracing::info!("{key} has no readable config.json; estimating its context memory"),
                }
                found
            }
        })
        .await
        .ok()?;
        self.files.lock().ok()?.insert(wanted, found.clone());
        found
    }

    /// See `ContextLayout::one_job`.
    fn takes_one_job(&self, model_id: &str) -> bool {
        let files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let one_job = |f: &Option<layout::Installed>| f.as_ref()?.layout.map(|l| l.one_job);
        files.iter().any(|((key, _), found)| key == model_id && one_job(found) == Some(true))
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
pub(super) struct ThinkTagParser {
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
    /// the closing tag. A model with levels, such as Muse Glimmer, can't be told apart that way: it
    /// may answer without thinking first, and that answer must not pass for a thought.
    fn always_on(&self) -> bool {
        self.options.iter().all(|o| o == "on") && self.has("on")
    }

    /// The model's own setting that comes closest to the wish, or none when it has nothing like it.
    fn setting(&self, wanted: Reasoning) -> Option<&'static str> {
        match wanted {
            Reasoning::Off if self.has("off") => Some("off"),
            // The least it can do
            Reasoning::Off | Reasoning::Low if self.has("low") => Some("low"),
            Reasoning::Medium if self.has("medium") => Some("medium"),
            Reasoning::Medium | Reasoning::High if self.has("high") => Some("high"),
            // Only on or off: "on" is the default for nearly all of them
            Reasoning::Low | Reasoning::Medium | Reasoning::High
                if self.has("on") && self.default.as_deref() == Some("off") =>
            {
                Some("on")
            }
            _ => None,
        }
    }
}

impl ThinkTagParser {
    pub(super) fn new(assumed: bool) -> Self {
        Self {
            state: ThinkState::Start { assumed },
            pending: String::new(),
            close_tag: DEFAULT_CLOSE_TAG,
        }
    }

    /// LM Studio already sends reasoning in its own field, so the text field is all answer.
    pub(super) fn on_native_reasoning(&mut self) {
        if self.state != ThinkState::Thinking {
            self.state = ThinkState::Answer;
        }
    }

    /// True when everything so far was taken for reasoning without any tag to prove it.
    pub(super) fn unconfirmed(&self) -> bool {
        matches!(
            self.state,
            ThinkState::Start { assumed: true } | ThinkState::Assumed
        )
    }

    /// Feeds a text delta and returns `(is_thought, chunk)` slices ready to emit.
    pub(super) fn push(&mut self, delta: &str) -> Vec<(bool, String)> {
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

    pub(super) fn flush(&mut self) -> Option<(bool, String)> {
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

pub(super) fn extract_error_detail(body: &str) -> String {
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
            let reasoning_options = reasoning.options.clone();
            let reasoning_default = reasoning.default.clone();
            let can_think = reasoning.supported || model_starts_in_think(&id);
            if let Ok(mut known) = self.reasoning.lock() {
                known.insert(id.clone(), reasoning);
            }
            let params_string = item.get("params_string").and_then(Value::as_str);
            // Only MLX models come with a config file
            let files = if format.eq_ignore_ascii_case("mlx") {
                self.files_of(&id, size_bytes).await
            } else {
                None
            };
            let thinking_hidden =
                reasoning_options.is_empty() && files.as_ref().is_some_and(|f| f.thinking_switch);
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
                    supports_reasoning: can_think || thinking_hidden,
                    reasoning_options,
                    reasoning_default,
                    thinking_hidden,
                    weights: files.as_ref().and_then(|f| f.weights.clone()),
                    instance_ids,
                    kv_bytes_per_token: 0,
                    kv_fixed_bytes: 0,
                    parallel_jobs,
                    read_bytes_per_token: 0,
                    pile_bytes_per_token: 0,
                    one_job: false,
                    layout_known: false,
                    work_bytes: 0,
                    active_param_ratio: 1.0,
                }
                .with_sizing(params_string)
                .with_layout(files.and_then(|f| f.layout)),
            );
        }

        Ok(out)
    }

    async fn load_model(&self, model_id: &str, context_length: u32) -> Result<ProgressStream> {
        let (tx, rx) = mpsc::channel(16);
        let url = format!("{}/api/v1/models/load", self.base_url);
        let client = self.client.clone();
        let id = model_id.to_string();
        let one_job = self.takes_one_job(model_id);

        tokio::spawn(async move {
            let start = LoadProgressUpdate {
                model_id: id.clone(),
                pct: 0.0, // LM Studio doesn't report how far a load is
                done: false,
                failed: false,
                error: None,
                context_length: None,
                instance_id: None,
            };
            if tx.send(start.clone()).await.is_err() {
                return;
            }

            let mut wanted = json!({
                "model": id,
                "context_length": context_length,
                // LM Studio may load with less than was asked for
                "echo_load_config": true,
            });
            let plain = wanted.clone();
            wanted["flash_attention"] = json!(true);
            wanted["offload_kv_cache_to_gpu"] = json!(true);
            if one_job {
                wanted["parallel"] = json!(1);
            }
            let load = async |body: &Value| -> Result<Value, String> {
                let sent = client.post(&url).timeout(LOAD_MODEL_TIMEOUT).json(body).send().await;
                let resp = sent.map_err(|err| format!("LM Studio load request failed: {err}"))?;
                let status = resp.status();
                if status.is_success() {
                    return Ok(resp.json().await.unwrap_or_default());
                }
                let detail = extract_error_detail(&resp.text().await.unwrap_or_default());
                Err(format!("LM Studio load failed (HTTP {status}): {detail}"))
            };
            let mut loaded = load(&wanted).await;
            // An older LM Studio refuses a setting it doesn't know. Every other refusal stands, or
            // a model that is too large would be tried twice
            if loaded.as_ref().is_err_and(|why| why.contains("nrecognized key")) {
                loaded = load(&plain).await;
            }
            let update = LoadProgressUpdate { model_id: id, pct: 0.0, done: true, ..start };
            let _ = tx
                .send(match loaded {
                    Ok(body) => LoadProgressUpdate {
                        pct: 100.0,
                        context_length: body
                            .pointer("/load_config/context_length")
                            .and_then(Value::as_u64)
                            .map(|n| n as u32),
                        instance_id: body["instance_id"].as_str().map(ToString::to_string),
                        ..update
                    },
                    Err(why) => {
                        tracing::error!("{why}");
                        LoadProgressUpdate { failed: true, error: Some(why), ..update }
                    }
                })
                .await;
        });

        Ok(rx)
    }

    fn thinking_level(&self, model_id: &str, wanted: Option<Reasoning>) -> Option<String> {
        let support = self.reasoning_support(model_id);
        let set = wanted.and_then(|wanted| support.setting(wanted));
        set.map(ToString::to_string).or(support.default)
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
        let support = self.reasoning_support(&req.model_id);
        let thinking = req.reasoning.and_then(|wanted| support.setting(wanted));

        let mut messages = req.messages;
        if let (Some(text), Some(first)) = (&req.instructions, messages.first_mut()) {
            // Not a system message: some chat templates refuse those. And the same at both addresses,
            // or the second message of a chat would make the model read the first one again
            first.content = format!("{text}\n\n{}", first.content);
        }
        // Off. A penalty for repeating drops digits and parts of paths from copied text
        let repeat_penalty = 1.0;
        let mut first_message = match messages.as_slice() {
            // Not stored: GLASSROOM keeps the chats, and what LM Studio keeps is on its disk for good
            [only] if only.role == "user" => Some(json!({
                "model": req.model_id,
                "input": only.content,
                "stream": true,
                "store": false,
                "repeat_penalty": repeat_penalty,
            })),
            _ => None,
        };
        let mut whole_chat = json!({
            "model": req.model_id,
            "messages": messages,
            "stream": true,
            "stream_options": { "include_usage": true },
            "repeat_penalty": repeat_penalty,
        });
        if let Some(most) = req.max_tokens {
            whole_chat["max_tokens"] = json!(most);
            if let Some(body) = &mut first_message {
                body["max_output_tokens"] = json!(most);
            }
        }

        let asking = Asking {
            client: self.client.clone(),
            base_url: self.base_url.clone(),
            starts_in_think: self.starts_in_think(&req.model_id),
            model_id: req.model_id,
            max_tokens: req.max_tokens,
            first_wait: self.first_token_timeout,
            next_wait: self.idle_timeout,
            blocks: tx.clone(),
            over: AtomicBool::new(false),
        };
        let broken_off = Arc::clone(&self.broken_off);
        tokio::spawn(async move {
            // Another answer may be broken off during the pause, so it counts from the latest one
            loop {
                let last = broken_off.lock().ok().and_then(|all| all.get(&asking.model_id).copied());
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
            let work = async {
                if let Some(body) = first_message
                    && asking.ask(Address::New, body, thinking).await
                {
                    return;
                }
                asking.ask(Address::Old, whole_chat, thinking).await;
            };
            // Stop drops the receiver. Dropping the request too closes the connection, which is
            // the only way to tell LM Studio to stop, even while it is still reading the prompt.
            tokio::select! {
                _ = tx.closed() => {}
                _ = work => {}
            }
            if !asking.over.load(Ordering::Relaxed)
                && let Ok(mut all) = broken_off.lock()
            {
                all.insert(asking.model_id, Instant::now());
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
        let settings = |m: ReasoningSupport| [Off, Low, Medium, High].map(|r| m.setting(r));
        assert_eq!(settings(model(&["off", "on"], "on")), [Some("off"), None, None, None]);
        assert_eq!(
            settings(model(&["off", "on"], "off")),
            [Some("off"), Some("on"), Some("on"), Some("on")]
        );
        assert_eq!(
            settings(model(&["low", "medium", "high"], "medium")),
            [Some("low"), Some("low"), Some("medium"), Some("high")]
        );
        // Qwen4 has no "medium", and says "high" is its default
        let qwen4 = model(&["off", "low", "high", "xhigh"], "high");
        assert_eq!(settings(qwen4.clone()), [Some("off"), Some("low"), Some("high"), Some("high")]);
        assert_eq!(settings(model(&["on"], "on")), [None; 4]);
        // Only a plain "on" tells that the output begins in the middle of a thought
        let muse = model(&["low", "medium", "high", "xhigh"], "xhigh");
        assert!(!muse.always_on() && !qwen4.always_on() && muse.supported);
        assert_eq!(settings(ReasoningSupport::default()), [None; 4]);
    }
}
