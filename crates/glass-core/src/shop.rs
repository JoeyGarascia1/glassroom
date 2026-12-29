//! The Model Shop: models on Hugging Face that LM Studio can download.

use crate::provider::layout::{self, ContextLayout};
use crate::provider::{ModelFamily, ModelInfo, ModelState};
use anyhow::{Context, Result, bail};
use futures::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

const HUGGING_FACE: &str = "https://huggingface.co";

/// What Hugging Face only sends when asked. It refuses the whole request over a field that it has
/// for one model but not for a list, such as `usedStorage`. `live_hugging_face` checks this.
const FIELDS: [&str; 6] = ["safetensors", "gguf", "downloads", "likes", "createdAt", "pipeline_tag"];

/// Kinds of models that can chat. Many others are listed, for speech or pictures.
const CHAT_KINDS: [&str; 3] = ["text-generation", "image-text-to-text", "any-to-any"];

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
    /// Hugging Face says how large the files are. Otherwise the size is guessed from the name
    #[serde(default)]
    pub size_is_exact: bool,
    pub max_context_length: u32,
    pub downloads: u64,
    pub likes: u64,
    pub url: String,
    pub summary: String,
    /// Memory for the model and its chats, with the settings as they are
    #[serde(default)]
    pub needed_gb: f64,
    /// Which smaller setting would let it fit, if it doesn't at all
    #[serde(default)]
    pub fits_with: Option<String>,
    #[serde(default)]
    pub installed: bool,
    /// Which of several GGUF files is meant, so LM Studio takes the one shown here
    #[serde(default)]
    pub gguf_file: Option<String>,
}

/// What Hugging Face says about one model beyond the list.
#[derive(Clone, Default)]
struct Published {
    layout: Option<ContextLayout>,
    longest_context: Option<u32>,
    gguf: Option<GgufFile>,
    /// Only guesses ahead for a larger model
    is_helper: bool,
}

/// The file of a GGUF repository that is shown and downloaded.
#[derive(Debug, Clone, PartialEq)]
struct GgufFile {
    quantization: String,
    /// With all its parts and the file for pictures
    size_gb: f64,
    /// There are others, so LM Studio has to be told
    one_of_several: bool,
}

/// Kept until the app closes, because a published model hardly ever changes.
static PUBLISHED: LazyLock<Mutex<HashMap<String, Published>>> = LazyLock::new(Mutex::default);

fn published() -> MutexGuard<'static, HashMap<String, Published>> {
    PUBLISHED.lock().unwrap_or_else(|e| e.into_inner())
}

fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder().timeout(Duration::from_secs(8)).user_agent("GLASSROOM/0.1").build()
}

/// Asks for the `config.json` of every MLX model in the list and for the files of every GGUF one.
/// Whichever isn't there after three seconds is estimated from the model's name, as for an installed
/// model without one.
pub async fn read_details(items: &[ShopModelItem]) {
    let Ok(client) = client() else { return };
    let unknown: Vec<(String, bool)> = {
        let known = published();
        let new = items.iter().filter(|item| !known.contains_key(&item.id));
        new.map(|item| (item.id.clone(), item.format == "gguf")).collect()
    };
    let asking = futures::stream::iter(unknown).for_each_concurrent(12, |(id, gguf)| {
        let client = &client;
        async move {
            let url = if gguf {
                format!("{HUGGING_FACE}/api/models/{id}/tree/main")
            } else {
                format!("{HUGGING_FACE}/{id}/raw/main/config.json")
            };
            let Ok(answer) = client.get(url).send().await else { return };
            if !answer.status().is_success() {
                return;
            }
            if let Ok(answer) = answer.json::<Value>().await {
                let details = if gguf {
                    Published { gguf: gguf_file(&answer), ..Default::default() }
                } else {
                    let (layout, longest_context) = layout::of_config(&answer);
                    Published { layout, longest_context, gguf: None, is_helper: guesses_ahead(&answer) }
                };
                published().insert(id, details);
            }
        }
    });
    let _ = tokio::time::timeout(Duration::from_secs(3), asking).await;
}

/// Which file of a GGUF repository LM Studio should take: the usual kind, or the only one there is.
fn gguf_file(files: &Value) -> Option<GgufFile> {
    let (mut models, mut eyes) = (Vec::<(String, u64)>::new(), Vec::new());
    for file in files.as_array()? {
        let (Some(path), Some(size)) = (file["path"].as_str(), file["size"].as_u64()) else { continue };
        let Some(name) = path.strip_suffix(".gguf") else { continue };
        if name.to_lowercase().contains("mmproj") {
            eyes.push(size);
            continue;
        }
        // A small helper that guesses ahead for the model beside it, no model to choose
        if name.rsplit('/').next().is_some_and(|name| name.to_lowercase().starts_with("dflash-")) {
            continue;
        }
        let name = layout::gguf_part(path).map_or(name, |(model, _)| model);
        match models.iter_mut().find(|(known, _)| known == name) {
            Some((_, total)) => *total += size,
            None => models.push((name.to_string(), size)),
        }
    }
    let one_of_several = models.len() > 1;
    let usual = |name: &str| name.to_uppercase().ends_with(USUAL_GGUF);
    let (name, size) = models.into_iter().find(|(name, _)| !one_of_several || usual(name))?;
    Some(GgufFile {
        quantization: if usual(&name) {
            USUAL_GGUF.to_string()
        } else {
            name.rsplit('-').next().unwrap_or_default().to_uppercase()
        },
        size_gb: (size + eyes.into_iter().min().unwrap_or(0)) as f64 / 1024f64.powi(3),
        one_of_several,
    })
}

/// Names of the kinds of small models that only guess ahead for the one they were made for. They
/// carry its name and answer nothing by themselves.
const HELPERS: [&str; 4] = ["lilicorr", "dflash", "dspark", "dfly"];

/// Whether a published `config.json` belongs to such a helper.
fn guesses_ahead(config: &Value) -> bool {
    let kind = config["model_type"].as_str().unwrap_or_default();
    let built = config["architectures"][0].as_str().unwrap_or_default().to_lowercase();
    kind.ends_with("_assistant")
        || kind.ends_with("_mtp")
        || built.contains("draftmodel")
        || HELPERS.iter().any(|name| built.contains(name))
}

/// Hugging Face's own label for them doesn't help: many full models carry it too.
pub fn is_helper(item: &ShopModelItem) -> bool {
    let name = item.id.to_lowercase();
    HELPERS.iter().any(|helper| name.contains(helper))
        || published().get(&item.id).is_some_and(|known| known.is_helper)
}

/// Fills in what `read_details` found out. The list gives the size of a GGUF repository's first
/// file, which often isn't the one LM Studio takes.
pub fn add_details(item: &mut ShopModelItem) {
    if item.format != "gguf" {
        return;
    }
    let known = published().get(&item.id).cloned();
    let looked = known.is_some();
    let file = known.and_then(|known| known.gguf);
    let label = match &file {
        Some(file) => format!("GGUF {}", file.quantization),
        // It has several files and none of the usual kind, so LM Studio chooses
        None if looked => "GGUF".to_string(),
        None => item.quantization.clone(),
    };
    item.summary = item.summary.replace(&item.quantization, &label);
    item.quantization = label;
    let Some(file) = file else {
        item.size_is_exact = false;
        return;
    };
    item.estimated_size_gb = ((file.size_gb * 10.0).round() / 10.0).max(0.1);
    item.size_is_exact = true;
    item.gguf_file = file.one_of_several.then_some(file.quantization);
}

/// The model as it would be here once it is downloaded.
pub fn as_installed(item: &ShopModelItem) -> ModelInfo {
    let known = published().get(&item.id).cloned().unwrap_or_default();
    let mut model = shop_item_to_model_info(item).with_layout(known.layout);
    model.max_context_length = known.longest_context.unwrap_or(model.max_context_length);
    model
}

/// Models on Hugging Face from LM Studio's or the MLX community, or MLX models from anyone.
pub async fn search_model_shop(
    source: &str,
    query: Option<&str>,
    newest: bool,
) -> Result<Vec<ShopModelItem>> {
    let answer = client()?
        .get(format!("{HUGGING_FACE}/api/models"))
        .query(&request(source, query, newest))
        .send()
        .await
        .context("Hugging Face can't be reached. Is this Mac online?")?;
    if !answer.status().is_success() {
        bail!("Hugging Face refused the search ({}).", answer.status());
    }
    let list: Vec<Value> = answer.json().await.context("Hugging Face's answer was cut off.")?;
    Ok(list.iter().filter_map(|model| parse(model, source)).collect())
}

fn request<'a>(source: &'a str, query: Option<&'a str>, newest: bool) -> Vec<(&'a str, &'a str)> {
    let mut params = vec![
        ("sort", if newest { "createdAt" } else { "downloads" }),
        ("direction", "-1"),
        ("limit", "40"),
        match source {
            "lmstudio-community" | "mlx-community" => ("author", source),
            _ => ("filter", "mlx"),
        },
    ];
    params.extend(FIELDS.map(|field| ("expand[]", field)));
    params.extend(query.map(str::trim).filter(|q| !q.is_empty()).map(|q| ("search", q)));
    params
}

fn parse(model: &Value, source: &str) -> Option<ShopModelItem> {
    let id = model["id"].as_str()?.to_string();
    if model["pipeline_tag"].as_str().is_some_and(|kind| !CHAT_KINDS.contains(&kind)) {
        return None;
    }
    let (author, name) = id.split_once('/').unwrap_or((source, &id));
    let lower = id.to_lowercase();
    let format = if model["gguf"].is_object() || lower.contains("gguf") { "gguf" } else { "mlx" };
    let quantization = quantization(name, format);
    let files = ["safetensors", "gguf"]
        .iter()
        .find_map(|kind| model[kind]["totalFileSize"].as_f64())
        .map(|bytes| bytes / (1024.0 * 1024.0 * 1024.0));
    let size_gb = files.unwrap_or_else(|| guess_size_gb(&lower));

    Some(ShopModelItem {
        url: format!("{HUGGING_FACE}/{id}"),
        display_name: clean_title(name),
        author: author.to_string(),
        source: source.to_string(),
        family: infer_family(&lower),
        summary: format!(
            "{quantization} · {} ({} format) from {author}",
            if size_gb < 10.0 {
                "Compact / 8–16 GB friendly"
            } else if size_gb < 45.0 {
                "Workstation / 64 GB+"
            } else {
                "Frontier Local / 128 GB class"
            },
            format.to_uppercase(),
        ),
        quantization,
        format: format.to_string(),
        estimated_size_gb: ((size_gb * 10.0).round() / 10.0).max(0.1),
        size_is_exact: files.is_some(),
        max_context_length: model["gguf"]["context_length"].as_u64().map_or(131_072, |n| n as u32),
        downloads: model["downloads"].as_u64().unwrap_or(0),
        likes: model["likes"].as_u64().unwrap_or(0),
        needed_gb: 0.0,
        fits_with: None,
        installed: false,
        gguf_file: None,
        id,
    })
}

/// The model as the pretend engine of mock mode lists it once it is "downloaded".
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
        reasoning_default: None,
        thinking_hidden: false,
        weights: None,
        instance_ids: Vec::new(),
        kv_bytes_per_token: 0,
        kv_fixed_bytes: 0,
        parallel_jobs: 0,
        read_bytes_per_token: 0,
        pile_bytes_per_token: 0,
        one_job: false,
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

/// Of several GGUF files, the usual choice between size and quality.
const USUAL_GGUF: &str = "Q4_K_M";

/// Bits per weight in a name: `4bit`, `6-bit`, `2.5bit`, `Q8_0`, `oQ4e`.
static BITS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^0-9.])(\d(?:\.\d)?)[-_ ]?bit|(?:^|[^a-z])o?q(\d(?:\.\d)?)").expect("a fixed pattern")
});

fn bits(name: &str) -> Option<&str> {
    let found = BITS.captures(name)?;
    found.get(1).or_else(|| found.get(2)).map(|m| m.as_str())
}

fn quantization(name: &str, format: &str) -> String {
    let lower = name.to_lowercase();
    match bits(name) {
        Some(bits) => format!("{} {bits}-bit", format.to_uppercase()),
        // LM Studio takes this one of several files
        None if format == "gguf" => format!("GGUF {USUAL_GGUF}"),
        None if ["bf16", "fp16", "-f16"].iter().any(|kind| lower.contains(kind)) => "16-bit".to_string(),
        None => "MLX".to_string(),
    }
}

/// From the number of parameters and the bits in the name, for models without a size.
fn guess_size_gb(lower: &str) -> f64 {
    let params_b = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .filter_map(|part| part.strip_suffix('b')?.parse::<f64>().ok())
        .find(|billions| (0.3..=2000.0).contains(billions))
        .unwrap_or(8.0);
    let bits = if lower.contains("bf16") || lower.contains("fp16") {
        16.0
    } else {
        bits(lower).and_then(|bits| bits.parse().ok()).unwrap_or(4.0)
    };
    // Smaller weights come with half a bit of scale
    params_b * (bits + 0.5) / 8.0 * 1e9 / (1024.0 * 1024.0 * 1024.0)
}

fn clean_title(repo_name: &str) -> String {
    repo_name
        .replace(['-', '_'], " ")
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// As published in December 2026
    #[test]
    fn helpers_of_larger_models_are_no_models() {
        let config = |kind: &str, built: &str| guesses_ahead(&json!({"model_type": kind, "architectures": [built]}));
        assert!(config("gemma4_assistant", "Gemma4AssistantForCausalLM"));
        assert!(config("qwen3", "DFlash2DraftModel"));
        assert!(config("qwen3", "Qwen3DSparkModel"));
        assert!(config("eagle", "EagleDraftModel"));
        assert!(guesses_ahead(&json!({"model_type": "qwen3_5_mtp"})));
        assert!(!config("qwen3_5", "Qwen3_5ForConditionalGeneration"));
        assert!(!guesses_ahead(&json!({})));
        let helper = |id: &str| is_helper(&parse(&json!({"id": id}), "x").unwrap());
        assert!(helper("lmstudio-community/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-NVFP4-LiLiCorr-GGUF"));
        assert!(helper("lmstudio-community/NVIDIA-Nemotron-3.5-Bolt-E4B-DFlash-GGUF"));
        assert!(!helper("lmstudio-community/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-GGUF"));
        // A full model with a helper built in
        assert!(!helper("mlx-community/Qwen3.8-27B-oQ8-mtp"));
    }

    #[test]
    fn a_gguf_size_belongs_to_the_file_that_is_downloaded() {
        let file = |path: &str, size: u64| json!({"path": path, "size": size, "type": "file"});
        const GB: u64 = 1 << 30;
        let several = json!([
            file("README.md", 5), file("M-Q3_K_L.gguf", 13 * GB), file("M-Q4_K_M.gguf", 17 * GB),
            file("M-Q8_0.gguf", 30 * GB), file("mmproj-M-f16.gguf", GB),
        ]);
        let found = gguf_file(&several).unwrap();
        assert_eq!((found.quantization.as_str(), found.size_gb, found.one_of_several), ("Q4_K_M", 18.0, true));
        // The only one, in two parts
        let parts = json!([file("O-MXFP4-00001-of-00002.gguf", 37 * GB), file("O-MXFP4-00002-of-00002.gguf", 22 * GB)]);
        let found = gguf_file(&parts).unwrap();
        assert_eq!((found.quantization.as_str(), found.size_gb, found.one_of_several), ("MXFP4", 59.0, false));
        // Nobody knows which of these LM Studio takes
        assert_eq!(gguf_file(&json!([file("M-Q6_K.gguf", GB), file("M-Q8_0.gguf", GB)])), None);

        // The second one only helps the first
        let helped = json!([file("Muse-INT4-Q4_K.gguf", 18 * GB), file("dflash-Muse-INT4-Q4_K.gguf", GB)]);
        let found = gguf_file(&helped).unwrap();
        assert_eq!((found.quantization.as_str(), found.size_gb, found.one_of_several), ("Q4_K", 18.0, false));

        let list = json!({"id": "x/A-Test-GGUF", "gguf": {"total": 1, "totalFileSize": 13 * GB}});
        let mut item = parse(&list, "x").unwrap();
        add_details(&mut item);
        assert!(!item.size_is_exact, "the size of some file");
        published().insert(item.id.clone(), Published { gguf: gguf_file(&several), ..Default::default() });
        add_details(&mut item);
        assert_eq!((item.estimated_size_gb, item.size_is_exact, item.gguf_file.as_deref()), (18.0, true, Some("Q4_K_M")));

        // No name of a file that isn't there
        let list = json!({"id": "x/B-Test-GGUF", "gguf": {"total": 1, "totalFileSize": 13 * GB}});
        let mut item = parse(&list, "x").unwrap();
        let unusual = json!([file("B-BF16.gguf", 90 * GB), file("B-MXFP4_MOE.gguf", 50 * GB)]);
        published().insert(item.id.clone(), Published { gguf: gguf_file(&unusual), ..Default::default() });
        add_details(&mut item);
        assert_eq!((item.quantization.as_str(), item.size_is_exact, item.gguf_file.as_deref()), ("GGUF", false, None));
        assert!(!item.summary.contains("Q4_K_M"), "{}", item.summary);
    }

    #[test]
    fn asks_only_for_what_a_list_has() {
        let asked = request("mlx-community", Some(" qwen "), true);
        let of = |name| -> Vec<&str> { asked.iter().filter(|(n, _)| *n == name).map(|(_, v)| *v).collect() };
        assert_eq!((of("author"), of("search"), of("sort")), (vec!["mlx-community"], vec!["qwen"], vec!["createdAt"]));
        for refused in ["usedStorage", "size", "siblings"] {
            assert!(!of("expand[]").contains(&refused));
        }
        let everyone = request("huggingface", Some("  "), false);
        assert!(everyone.contains(&("filter", "mlx")) && everyone.contains(&("sort", "downloads")));
        assert!(!everyone.iter().any(|(name, _)| ["author", "search"].contains(name)));
    }

    #[test]
    fn sizes_are_those_of_the_files() {
        // As Hugging Face sends them. By its name, the first one would be 20 GB
        let mlx = json!({
            "id": "lmstudio-community/Qwen4-35B-A3B-MLX-4bit", "pipeline_tag": "image-text-to-text",
            "downloads": 7, "likes": 3, "createdAt": "2026-12-04T18:47:10.000Z",
            "safetensors": {"parameters": {"U32": 55_516_348_416u64}, "total": 55_964_637_075u64, "totalFileSize": 32_124_000_000u64},
        });
        let item = parse(&mlx, "lmstudio-community").unwrap();
        assert_eq!((item.estimated_size_gb, item.size_is_exact), (29.9, true));
        assert_eq!((item.quantization.as_str(), item.format.as_str()), ("MLX 4-bit", "mlx"));
        assert_eq!((item.downloads, item.likes, item.author.as_str()), (7, 3, "lmstudio-community"));

        let gguf = json!({
            "id": "lmstudio-community/Qwen4-35B-A3B-GGUF",
            "gguf": {"total": 56_376_690_560u64, "totalFileSize": 36_078_191_840u64, "context_length": 1_048_576},
        });
        let item = parse(&gguf, "lmstudio-community").unwrap();
        assert_eq!((item.estimated_size_gb, item.max_context_length), (33.6, 1_048_576));
        assert_eq!((item.quantization.as_str(), item.format.as_str()), ("GGUF Q4_K_M", "gguf"));

        // An old upload without a size is guessed, and marked so
        let old = parse(&json!({"id": "mlx-community/gemma-3-27b-it-4bit"}), "mlx-community").unwrap();
        assert!(!old.size_is_exact && (13.0..16.0).contains(&old.estimated_size_gb), "{old:?}");
        // Speech and pictures aren't for chatting
        let speech = json!({"id": "mlx-community/parakeet-tdt-0.6b-v3", "pipeline_tag": "automatic-speech-recognition"});
        assert!(parse(&speech, "mlx-community").is_none());
    }

    #[test]
    fn bits_are_read_from_the_name() {
        for (name, expected) in [
            ("Qwen3.8-27B-MLX-5bit", Some("5")),
            ("Qwen4-35B-A3B-oQ4e-mtp", Some("4")),
            ("Agent-Venus-35BA3B-LayerFit-MLX-2.5bit", Some("2.5")),
            ("OkiAI-Sarashina-3B-MLX-Avg8bit", Some("8")),
            ("Meta-Llama-3.1-8B-Instruct-Q6_K-GGUF", Some("6")),
            ("Qwen4-35B-A3B", None),
            ("orpheus-3b-0.1-ft-bf16", None),
        ] {
            assert_eq!(bits(name), expected, "{name}");
        }
    }

    /// Run by `scripts/check.sh --live`.
    #[tokio::test]
    #[ignore = "asks Hugging Face"]
    async fn live_hugging_face() {
        for source in ["lmstudio-community", "mlx-community", "huggingface"] {
            for newest in [false, true] {
                let found = search_model_shop(source, Some("qwen"), newest).await.unwrap();
                let exact = found.iter().filter(|m| m.size_is_exact).count();
                assert!(found.len() > 5 && exact * 3 > found.len(), "{source}: {exact} of {}", found.len());
                read_details(&found).await;
                let mlx: Vec<_> = found.iter().filter(|m| m.format == "mlx").map(as_installed).collect();
                let known = mlx.iter().filter(|m| m.layout_known).count();
                assert!(known * 2 >= mlx.len(), "{source}: the layout of {known} of {}", mlx.len());
            }
        }
        for (source, name) in [("lmstudio-community", "LiLiCorr"), ("mlx-community", "gemma-4-31B-it-qat-assistant"), ("mlx-community", "Qwen3.8-27B-MTP-4bit")] {
            let found = search_model_shop(source, Some(name), false).await.unwrap();
            read_details(&found).await;
            assert!(!found.is_empty() && found.iter().all(is_helper), "{name}");
        }
        // Its list names the size of the smaller Q3_K_L file, 13.6 GB
        let mut found = search_model_shop("lmstudio-community", Some("Qwen3-30B-A3B-GGUF"), false).await.unwrap();
        read_details(&found).await;
        found.iter_mut().for_each(add_details);
        let item = found.iter().find(|m| m.id == "lmstudio-community/Qwen3-30B-A3B-GGUF").unwrap();
        assert_eq!((item.estimated_size_gb, item.gguf_file.as_deref()), (17.4, Some("Q4_K_M")));
        let gguf: Vec<_> = found.iter().filter(|m| m.format == "gguf").collect();
        let exact = gguf.iter().filter(|m| m.size_is_exact).count();
        println!("LOOK {exact} of {} GGUF sizes known", gguf.len());
    }
}
