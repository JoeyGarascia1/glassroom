mod answer;
pub mod layout;
pub mod lmstudio;
pub mod mock;
pub mod sizing;

use crate::diff::WorkspaceDiffSummary;
use anyhow::Result;
use async_trait::async_trait;
use layout::ContextLayout;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelFamily {
    Mistral,
    Qwen,
    Gemma,
    Llama,
    DeepSeek,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelState {
    Unloaded,
    Loading,
    Loaded,
    Unloading,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    pub family: ModelFamily,
    pub architecture: String,
    pub quantization: String,
    pub format: String,
    pub size_gb: f64,
    pub loaded_vram_gb: f64,
    pub max_context_length: u32,
    /// The context GLASSROOM uses, see `settle_context`
    pub active_context_length: u32,
    /// What the engine loaded the model with, if that is more than GLASSROOM uses. Otherwise 0
    #[serde(default)]
    pub reported_context_length: u32,
    pub state: ModelState,
    pub load_progress_pct: f32,
    pub avg_tok_per_sec: f32,
    pub avg_ttft_ms: u32,
    pub total_runs: u32,
    pub ttft_history_ms: Vec<u32>,
    pub tok_history: Vec<f32>,
    pub supports_tools: bool,
    pub supports_reasoning: bool,
    /// The reasoning settings LM Studio offers for this model, such as "off" and "on", or levels.
    #[serde(default)]
    pub reasoning_options: Vec<String>,
    /// The one it uses when nobody chooses, in LM Studio's words
    #[serde(default)]
    pub reasoning_default: Option<String>,
    /// The model has such a setting, but LM Studio doesn't offer it. Its API then refuses any level,
    /// and its older address ignores it (tried with 0.4.32), so the model thinks as it likes
    #[serde(default)]
    pub thinking_hidden: bool,
    /// Tells versions under the same name apart. Only known for MLX models
    #[serde(default)]
    pub weights: Option<String>,
    /// One per copy LM Studio holds in memory
    #[serde(default)]
    pub instance_ids: Vec<String>,
    /// Context memory each token costs one job. The guardrail and every "Fits" badge use this
    /// number and the next four, see `kv_cache_gb`.
    #[serde(default)]
    pub kv_bytes_per_token: u32,
    /// Context memory of one job that doesn't depend on the length
    #[serde(default)]
    pub kv_fixed_bytes: u64,
    /// Jobs that can each fill a context of their own, see `settle_jobs`
    #[serde(default)]
    pub parallel_jobs: u32,
    /// What reading a prompt takes for a moment, per token of context. The engine reads one prompt
    /// at a time, so this and the next one count once per model
    #[serde(default)]
    pub read_bytes_per_token: u32,
    /// Freed memory the engine piles up while jobs write, per token, times jobs x (jobs + 1)
    #[serde(default)]
    pub pile_bytes_per_token: u32,
    /// Takes one job at a time, see `ContextLayout::one_job`
    #[serde(default)]
    pub one_job: bool,
    /// False when the model's own files couldn't be read, so the figures come from its size
    #[serde(default)]
    pub layout_known: bool,
    /// Buffers and a safety margin
    #[serde(default)]
    pub work_bytes: u64,
    /// Share of the weights read per generated token (1.0 dense, below 1.0 mixture-of-experts).
    #[serde(default = "dense_ratio")]
    pub active_param_ratio: f32,
}

/// Jobs LM Studio runs at once on a model, unless its settings say otherwise.
const LM_STUDIO_PARALLEL: u32 = 4;

/// MLX moves a growing context to a new place every 256 tokens and clears the old ones away every
/// 512. Small copies of Muse Glimmer and Qwen4 had 2.6 and 2.2 times their context lying around.
const OLD_COPIES: f64 = 2.5;

fn dense_ratio() -> f32 {
    1.0
}

impl ModelInfo {
    /// Whether this level of thinking can be chosen for the model. A plain switch has "on" instead.
    pub fn offers(&self, level: Reasoning) -> bool {
        let names: &[&str] = match level {
            Reasoning::Off => &["off", "none"],
            Reasoning::Low => &["low"],
            Reasoning::Medium => &["medium"],
            Reasoning::High => &["high", "on"],
        };
        self.reasoning_options.iter().any(|o| names.contains(&o.as_str()))
    }

    /// What becomes of a wish for this level, as in `ReasoningSupport::setting`: the closest one the
    /// model has, or none if it then works as it always does.
    pub fn closest(&self, wanted: Reasoning) -> Option<Reasoning> {
        let has_low = self.offers(Reasoning::Low);
        match wanted {
            level if self.offers(level) => Some(level),
            Reasoning::Off if has_low => Some(Reasoning::Low),
            // Qwen4 has nothing in between, and "medium" is asked for to judge something
            Reasoning::Medium if self.offers(Reasoning::High) => Some(Reasoning::High),
            // Only a switch, and it is on
            Reasoning::Low if !has_low && self.offers(Reasoning::High) => Some(Reasoning::High),
            _ => None,
        }
    }

    /// Estimates the derived sizing fields from the model's name, size and quantization.
    /// `params_string` is LM Studio's own, like "26B-A4B".
    pub fn with_sizing(mut self, params_string: Option<&str>) -> Self {
        let params_string = params_string.unwrap_or_default();
        let name = format!("{} {} {params_string}", self.id, self.architecture).to_lowercase();
        let params = sizing::parse_params_string(params_string)
            .or_else(|| sizing::params_from_name(&name))
            .unwrap_or_else(|| sizing::params_from_size(self.size_gb, &self.quantization));
        self.active_param_ratio = sizing::active_param_ratio(&name, params);
        self.kv_bytes_per_token = sizing::known_kv_bytes_per_token(&name, params)
            .unwrap_or_else(|| sizing::kv_bytes_per_token(params, self.active_param_ratio < 1.0));
        self.work_bytes = sizing::work_bytes(self.size_gb, self.is_mlx());
        self
    }

    /// Replaces the estimate with what the model's own config says.
    pub fn with_layout(mut self, layout: Option<ContextLayout>) -> Self {
        if let Some(known) = layout {
            self.kv_bytes_per_token = known.bytes_per_token;
            self.kv_fixed_bytes = known.fixed_bytes;
            self.read_bytes_per_token = known.read_bytes_per_token;
            self.pile_bytes_per_token = known.pile_bytes_per_token;
            self.one_job = known.one_job;
            self.layout_known = true;
        }
        self
    }

    fn is_mlx(&self) -> bool {
        self.format.eq_ignore_ascii_case("mlx")
    }

    /// Decides how many jobs to set memory aside for. MLX gives every job a context of its own, for
    /// as many jobs as LM Studio runs at once on this model. llama.cpp shares one between them.
    pub fn settle_jobs(&mut self, at_once: usize) {
        let engine = match self.parallel_jobs {
            _ if self.one_job || !self.is_mlx() => 1,
            0 => LM_STUDIO_PARALLEL,
            reported => reported,
        };
        self.parallel_jobs = engine.min(at_once as u32).max(1);
    }

    /// Memory (GB) the engine needs besides the weights: every job that can run at once with
    /// `context_length` tokens in use, one of them reading its prompt, and what MLX leaves behind
    /// while it writes. It gives that back near its own limit, not when another app needs the room.
    /// The old copies count for one full job: the sum already has every model at its longest with
    /// every job, which the few chats that may run at once can't do on two models.
    pub fn kv_cache_gb(&self, context_length: u32) -> f64 {
        let ctx = context_length as f64;
        let job = self.kv_bytes_per_token as f64 * ctx + self.kv_fixed_bytes as f64;
        let once = self.read_bytes_per_token as f64 * ctx + self.work_bytes as f64;
        let jobs = self.parallel_jobs.max(1) as f64;
        let pile = self.pile_bytes_per_token as f64 * ctx * jobs * (jobs + 1.0);
        let copies = if self.is_mlx() { OLD_COPIES } else { 0.0 };
        let old = copies * self.kv_bytes_per_token as f64 * ctx;
        let gb = (job * jobs + pile + old + once) / (1024.0 * 1024.0 * 1024.0);
        (gb * 10.0).round() / 10.0
    }

    /// Decides how much context a loaded model may use. LM Studio's MLX engine can load far more
    /// than it was asked for, and memory was only set aside for what was asked. A model loaded
    /// elsewhere keeps its size as long as that fits `budget_gb`; otherwise it gets `default`.
    pub fn settle_context(&mut self, asked: Option<u32>, default: u32, budget_gb: f64) {
        let reported = self.active_context_length;
        let too_big = || self.size_gb + self.kv_cache_gb(reported) > budget_gb;
        let most = match asked {
            Some(asked) => asked,
            None if reported == 0 || too_big() => default,
            None => reported,
        };
        let known = if reported == 0 { most } else { reported.min(most) };
        self.active_context_length = known.min(self.max_context_length).max(1024);
        self.reported_context_length = if reported > self.active_context_length {
            reported
        } else {
            0
        };
    }

    /// Context memory (GB) of a loaded model, all copies together. llama.cpp takes the memory for
    /// its whole context when it loads, MLX only as the context fills.
    pub fn loaded_kv_gb(&self) -> f64 {
        let held = if self.is_mlx() {
            self.active_context_length
        } else {
            self.active_context_length.max(self.reported_context_length)
        };
        self.kv_cache_gb(held) * self.instance_ids.len().max(1) as f64
    }

    /// Weights plus context (GB) of a loaded model, all copies together.
    pub fn loaded_total_gb(&self) -> f64 {
        self.loaded_vram_gb.max(self.size_gb) + self.loaded_kv_gb()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadProgressUpdate {
    pub model_id: String,
    pub pct: f32,
    pub done: bool,
    #[serde(default)]
    pub failed: bool,
    #[serde(default)]
    pub error: Option<String>,
    /// Once done: the context the model really runs with, if the engine says so
    #[serde(default)]
    pub context_length: Option<u32>,
    /// Once done: which copy this load made
    #[serde(default)]
    pub instance_id: Option<String>,
}

/// How much a reasoning model should think before it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum Reasoning {
    Off,
    Low,
    Medium,
    High,
}

impl Reasoning {
    pub fn as_str(self) -> &'static str {
        match self {
            Reasoning::Off => "off",
            Reasoning::Low => "low",
            Reasoning::Medium => "medium",
            Reasoning::High => "high",
        }
    }

    pub fn read(text: Option<String>) -> Option<Self> {
        serde_json::from_value(text?.into()).ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessageInput {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatStreamRequest {
    pub chat_id: String,
    pub model_id: String,
    pub messages: Vec<ChatMessageInput>,
    /// Standing instructions, sent ahead of the first message
    #[serde(default)]
    pub instructions: Option<String>,
    /// Empty means the model's own default
    #[serde(default)]
    pub reasoning: Option<Reasoning>,
    /// Longest answer, reasoning included. Without one the MLX engine never says that it ran out
    /// of room, and a model stuck in a loop goes on for good
    #[serde(default)]
    pub max_tokens: Option<u32>,
    pub previous_response_id: Option<String>,
    pub tools_enabled: bool,
    pub origin: String,
    pub simulate_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunStats {
    pub tok_per_sec: f32,
    pub ttft_ms: u32,
    pub prompt_tokens: u32,
    pub output_tokens: u32,
    pub total_ms: u64,
    pub response_id: Option<String>,
    /// The answer stopped because there was no room left, not because it was finished
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum StreamBlock {
    LoadProgress {
        pct: f32,
        model_id: String,
    },
    PromptEval {
        pct: f32,
        /// How long reading took in similar cases. Only for long texts, and if that is known
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_ms: Option<u64>,
    },
    ThoughtDelta(String),
    /// What was streamed as reasoning turned out to be the answer.
    ReasoningWasAnswer,
    ToolCallStart {
        id: String,
        name: String,
        args_json: String,
    },
    ToolCallResult {
        id: String,
        output: String,
        duration_ms: u64,
        exit_code: i32,
    },
    TextDelta(String),
    FileDiff(WorkspaceDiffSummary),
    RunStats(RunStats),
    Error(String),
}

pub type ProgressStream = mpsc::Receiver<LoadProgressUpdate>;
pub type StreamBlockReceiver = mpsc::Receiver<StreamBlock>;

#[async_trait]
pub trait InferenceProvider: Send + Sync {
    async fn list_models(&self) -> Result<Vec<ModelInfo>>;
    async fn load_model(&self, model_id: &str, context_length: u32) -> Result<ProgressStream>;
    async fn unload_model(&self, model_id: &str) -> Result<()>;
    async fn stream_chat(&self, req: ChatStreamRequest) -> Result<StreamBlockReceiver>;
    /// The level a model really thinks at when `wanted` is asked of it, in its own words. None if
    /// that isn't known.
    fn thinking_level(&self, _model_id: &str, _wanted: Option<Reasoning>) -> Option<String> {
        None
    }
    /// True when replies are invented for testing rather than produced by a model.
    fn is_mock(&self) -> bool {
        false
    }
}
