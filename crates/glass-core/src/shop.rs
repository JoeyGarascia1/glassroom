use crate::provider::{ModelFamily, ModelInfo, ModelState};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShopModelItem {
    pub id: String,
    pub display_name: String,
    pub author: String,
    pub source: String, // "lmstudio-community" | "mlx-community" | "huggingface"
    pub family: ModelFamily,
    pub quantization: String,
    pub format: String,
    pub estimated_size_gb: f64,
    #[serde(default)]
    pub size_is_exact: bool,
    #[serde(default)]
    pub created_at: Option<String>,
    pub max_context_length: u32,
    pub downloads: u64,
    pub likes: u64,
    pub url: String,
    pub summary: String,
}

/// Queries live Hugging Face model shops (`lmstudio-community`, `mlx-community`, or global MLX/GGUF),
/// gracefully falling back to a curated Apple Silicon catalog if offline.
pub async fn search_model_shop(source: &str, query: Option<&str>) -> Result<Vec<ShopModelItem>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .user_agent("GLASSROOM/0.1")
        .build()?;

    let mut params: Vec<(&str, String)> = vec![
        ("sort", "downloads".to_string()),
        ("direction", "-1".to_string()),
        ("limit", "24".to_string()),
        ("expand[]", "usedStorage".to_string()),
        ("expand[]", "createdAt".to_string()),
        ("expand[]", "lastModified".to_string()),
    ];

    match source {
        "lmstudio-community" => {
            params.push(("author", "lmstudio-community".to_string()));
        }
        "mlx-community" => {
            params.push(("author", "mlx-community".to_string()));
        }
        _ => {
            params.push(("filter", "mlx".to_string()));
        }
    }

    if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(("search", q.to_string()));
    }

    let resp = client
        .get("https://huggingface.co/api/models")
        .query(&params)
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => {
            let list: Vec<Value> = r.json().await.unwrap_or_default();
            let parsed: Vec<ShopModelItem> = list
                .into_iter()
                .filter_map(|v| parse_hf_model(&v, source))
                .collect();
            if !parsed.is_empty() {
                return Ok(parsed);
            }
        }
        Ok(r) => {
            tracing::warn!("Hugging Face shop returned HTTP {}", r.status());
        }
        Err(err) => {
            tracing::warn!("Hugging Face shop unreachable ({err}); serving curated fallback catalog");
        }
    }

    Ok(curated_fallback_catalog(source, query))
}

fn parse_hf_model(v: &Value, source: &str) -> Option<ShopModelItem> {
    let id = v.get("id").and_then(Value::as_str)?.to_string();
    let mut parts = id.splitn(2, '/');
    let author = parts.next().unwrap_or(source).to_string();
    let repo_name = parts.next().unwrap_or(&id).to_string();

    let downloads = v.get("downloads").and_then(Value::as_u64).unwrap_or(0);
    let likes = v.get("likes").and_then(Value::as_u64).unwrap_or(0);

    let lower = id.to_lowercase();
    let format = if lower.contains("gguf") {
        "gguf".to_string()
    } else {
        "mlx".to_string()
    };
    let quantization = infer_quantization(&lower);
    let exact_bytes = v
        .get("usedStorage")
        .and_then(Value::as_u64)
        .filter(|&b| b >= 100_000_000);
    let (estimated_size_gb, size_is_exact) = match exact_bytes {
        Some(bytes) => {
            let gb = (bytes as f64) / (1024.0 * 1024.0 * 1024.0);
            (((gb * 10.0).round() / 10.0).max(0.1), true)
        }
        None => (estimate_size_gb(&lower, &quantization), false),
    };
    let created_at = v
        .get("createdAt")
        .or_else(|| v.get("lastModified"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let family = infer_family(&lower);
    let display_name = clean_title(&repo_name);
    let max_context_length = if lower.contains("qwen") || lower.contains("llama-3") || lower.contains("mistral") {
        131072
    } else {
        32768
    };

    Some(ShopModelItem {
        url: format!("https://huggingface.co/{id}"),
        summary: format!(
            "{} · {} ({} format) from {}",
            quantization,
            if estimated_size_gb < 10.0 {
                "Compact / 8–16 GB friendly"
            } else if estimated_size_gb < 45.0 {
                "Workstation / 64 GB+"
            } else {
                "Frontier Local / 128 GB class"
            },
            format.to_uppercase(),
            author
        ),
        id,
        display_name,
        author,
        source: source.to_string(),
        family,
        quantization,
        format,
        estimated_size_gb,
        size_is_exact,
        created_at,
        max_context_length,
        downloads,
        likes,
    })
}

pub fn shop_item_to_model_info(item: &ShopModelItem) -> ModelInfo {
    ModelInfo {
        id: item.id.clone(),
        display_name: item.display_name.clone(),
        family: item.family,
        architecture: format!("{:?}-MLX", item.family),
        quantization: item.quantization.clone(),
        format: item.format.clone(),
        size_gb: item.estimated_size_gb,
        loaded_vram_gb: 0.0,
        max_context_length: item.max_context_length,
        active_context_length: item.max_context_length.min(32768),
        reported_context_length: 0,
        state: ModelState::Unloaded,
        load_progress_pct: 0.0,
        avg_tok_per_sec: if item.estimated_size_gb < 6.0 {
            132.0
        } else if item.estimated_size_gb < 20.0 {
            94.0
        } else {
            62.0
        },
        avg_ttft_ms: if item.estimated_size_gb < 10.0 { 190 } else { 410 },
        total_runs: 0,
        ttft_history_ms: Vec::new(),
        tok_history: Vec::new(),
        supports_tools: true,
        supports_reasoning: true,
        reasoning_options: Vec::new(),
        instance_ids: Vec::new(),
        kv_bytes_per_token: 0,
        kv_fixed_bytes: 0,
        parallel_jobs: 0,
        read_bytes_per_token: 0,
        pile_bytes_per_token: 0,
        layout_known: false,
        work_bytes: 0,
        active_param_ratio: 1.0,
    }
    .with_sizing(None)
}

fn infer_family(lower: &str) -> ModelFamily {
    if lower.contains("qwen") {
        ModelFamily::Qwen
    } else if lower.contains("mistral") || lower.contains("devstral") || lower.contains("ministral") {
        ModelFamily::Mistral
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

fn infer_quantization(lower: &str) -> String {
    if lower.contains("4bit") || lower.contains("q4") {
        "MLX 4-bit".to_string()
    } else if lower.contains("6bit") || lower.contains("q6") {
        "MLX 6-bit".to_string()
    } else if lower.contains("8bit") || lower.contains("q8") {
        "MLX 8-bit".to_string()
    } else if lower.contains("fp8") {
        "FP8".to_string()
    } else if lower.contains("bf16") || lower.contains("fp16") {
        "BF16".to_string()
    } else if lower.contains("gguf") {
        "GGUF Q4_K_M".to_string()
    } else {
        "MLX 4-bit".to_string()
    }
}

fn estimate_size_gb(lower: &str, quant: &str) -> f64 {
    // Parse parameter count token like "7b", "32b", "70b", "1.5b", "0.5b", "35b"
    let mut params_b: f64 = 8.0;
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '.') {
        if let Some(num_str) = token.strip_suffix('b') {
            if let Ok(val) = num_str.parse::<f64>() {
                if (0.3..=700.0).contains(&val) {
                    params_b = val;
                    break;
                }
            }
        }
    }
    let bytes_per_param = if quant.contains("BF16") {
        2.05
    } else if quant.contains("8-bit") || quant.contains("FP8") {
        1.08
    } else if quant.contains("6-bit") {
        0.82
    } else {
        0.58 // 4-bit + metadata overhead
    };
    let gb = (params_b * bytes_per_param).max(0.6);
    (gb * 10.0).round() / 10.0
}

fn clean_title(repo_name: &str) -> String {
    repo_name
        .replace(['-', '_'], " ")
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
}

fn curated_fallback_catalog(source: &str, query: Option<&str>) -> Vec<ShopModelItem> {
    let all = vec![
        ShopModelItem {
            id: "lmstudio-community/Qwen3-4B-MLX-4bit".to_string(),
            display_name: "Qwen3 4B MLX".to_string(),
            author: "lmstudio-community".to_string(),
            source: "lmstudio-community".to_string(),
            family: ModelFamily::Qwen,
            quantization: "MLX 4-bit".to_string(),
            format: "mlx".to_string(),
            estimated_size_gb: 2.5,
            size_is_exact: false,
            created_at: None,
            max_context_length: 32768,
            downloads: 418_200,
            likes: 1290,
            url: "https://huggingface.co/lmstudio-community/Qwen3-4B-MLX-4bit".to_string(),
            summary: "Ultra-fast local coding & reasoning model that fits comfortably in 8 GB MacBooks.".to_string(),
        },
        ShopModelItem {
            id: "lmstudio-community/gemma-3-4b-it-MLX-4bit".to_string(),
            display_name: "Gemma 3 4B Instruct".to_string(),
            author: "lmstudio-community".to_string(),
            source: "lmstudio-community".to_string(),
            family: ModelFamily::Gemma,
            quantization: "MLX 4-bit".to_string(),
            format: "mlx".to_string(),
            estimated_size_gb: 2.4,
            size_is_exact: false,
            created_at: None,
            max_context_length: 32768,
            downloads: 382_400,
            likes: 980,
            url: "https://huggingface.co/lmstudio-community/gemma-3-4b-it-MLX-4bit".to_string(),
            summary: "Lightweight Google Gemma MLX build ideal for 8 GB Apple Silicon.".to_string(),
        },
        ShopModelItem {
            id: "mlx-community/Qwen2.5-Coder-7B-Instruct-4bit".to_string(),
            display_name: "Qwen2.5 Coder 7B".to_string(),
            author: "mlx-community".to_string(),
            source: "mlx-community".to_string(),
            family: ModelFamily::Qwen,
            quantization: "MLX 4-bit".to_string(),
            format: "mlx".to_string(),
            estimated_size_gb: 4.4,
            size_is_exact: false,
            created_at: None,
            max_context_length: 65536,
            downloads: 612_000,
            likes: 1840,
            url: "https://huggingface.co/mlx-community/Qwen2.5-Coder-7B-Instruct-4bit".to_string(),
            summary: "High-accuracy local coding assistant tuned for Apple Metal MLX.".to_string(),
        },
        ShopModelItem {
            id: "lmstudio-community/DeepSeek-R1-Distill-Qwen-32B-MLX-4bit".to_string(),
            display_name: "DeepSeek R1 32B".to_string(),
            author: "lmstudio-community".to_string(),
            source: "lmstudio-community".to_string(),
            family: ModelFamily::DeepSeek,
            quantization: "MLX 4-bit".to_string(),
            format: "mlx".to_string(),
            estimated_size_gb: 18.6,
            size_is_exact: false,
            created_at: None,
            max_context_length: 65536,
            downloads: 524_900,
            likes: 2410,
            url: "https://huggingface.co/lmstudio-community/DeepSeek-R1-Distill-Qwen-32B-MLX-4bit".to_string(),
            summary: "Deep reasoning chain-of-thought powerhouse for 32 GB+ Apple Silicon.".to_string(),
        },
        ShopModelItem {
            id: "mlx-community/Llama-3.3-70B-Instruct-4bit".to_string(),
            display_name: "Llama 3.3 70B".to_string(),
            author: "mlx-community".to_string(),
            source: "mlx-community".to_string(),
            family: ModelFamily::Llama,
            quantization: "MLX 4-bit".to_string(),
            format: "mlx".to_string(),
            estimated_size_gb: 39.8,
            size_is_exact: false,
            created_at: None,
            max_context_length: 131072,
            downloads: 490_100,
            likes: 2150,
            url: "https://huggingface.co/mlx-community/Llama-3.3-70B-Instruct-4bit".to_string(),
            summary: "70B flagship dense model for 64–128 GB M-series workstations.".to_string(),
        },
        ShopModelItem {
            id: "mlx-community/Mistral-Large-123B-Instruct-4bit".to_string(),
            display_name: "Mistral Large 123B".to_string(),
            author: "mlx-community".to_string(),
            source: "mlx-community".to_string(),
            family: ModelFamily::Mistral,
            quantization: "MLX 4-bit".to_string(),
            format: "mlx".to_string(),
            estimated_size_gb: 71.4,
            size_is_exact: false,
            created_at: None,
            max_context_length: 131072,
            downloads: 215_300,
            likes: 1120,
            url: "https://huggingface.co/mlx-community/Mistral-Large-123B-Instruct-4bit".to_string(),
            summary: "Frontier-scale 123B local model requiring 128 GB Unified Memory (blocked on 8 GB hosts).".to_string(),
        },
    ];

    let q = query.map(|s| s.trim().to_lowercase()).unwrap_or_default();
    all.into_iter()
        .filter(|m| {
            let src_ok = source == "huggingface" || m.source == source;
            let q_ok = q.is_empty()
                || m.display_name.to_lowercase().includes(&q)
                || m.id.to_lowercase().includes(&q);
            src_ok && q_ok
        })
        .collect()
}

trait StrContainsExt {
    fn includes(&self, needle: &str) -> bool;
}
impl StrContainsExt for str {
    fn includes(&self, needle: &str) -> bool {
        self.contains(needle)
    }
}
