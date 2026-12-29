//! Reads how much memory a model's context takes from the model's own `config.json`.
//!
//! LM Studio's API gives a model's size but not its attention layout, and the size classes in
//! `sizing` are far off for models that keep only some of their layers in full. MLX models have the
//! file next to their weights; a GGUF model has none and keeps the size class.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Context memory of one job: what every token adds, and what is there however long it gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextLayout {
    pub bytes_per_token: u32,
    pub fixed_bytes: u64,
    /// What reading a prompt takes for a moment, for every token already in the context
    pub read_bytes_per_token: u32,
    /// Freed memory the engine doesn't hand back while jobs run, see `INDEX_PILE`
    pub pile_bytes_per_token: u32,
    /// Two jobs at once would fill the memory. So it is with models that keep only a small state in
    /// most of their layers and have no index, such as Qwen3.5 to 3.8: MLX then copies the context
    /// of every job for each new token. Small copies of Qwen3.8-27B left 1,700 bytes per token of
    /// context, job and written token, so 33 GB after two jobs of 20,000 tokens wrote 512. One job
    /// alone left nothing, and the real Qwen3.5-0.8B did the same on a smaller scale.
    pub one_job: bool,
}

/// Qwen4's full layers keep a search index next to the context. MLX copies the whole index for each
/// new token and drops the old copies only every 512 tokens. The pile is this many times the index,
/// times jobs x (jobs + 1), which fits 2, 6, 12 and 22 GB for one to four jobs of 48,000 tokens.
/// Scaled up from small arrays, never measured on the model.
const INDEX_PILE: u64 = 9;

/// MLX reads a prompt in pieces of this many tokens.
const READ_STEP: u64 = 2048;

/// Head sizes for which MLX has a fast path. With any other it writes out a score for each new
/// token against each earlier one, two bytes per head. Measured with MLX 0.32.5.
const FAST_HEAD_SIZES: [u64; 5] = [64, 72, 80, 96, 128];

/// What the files of an installed MLX model say about it.
#[derive(Debug, Clone)]
pub struct Installed {
    folder: PathBuf,
    /// Size and date of the weights, to notice when others take their place
    state: Option<(u64, SystemTime)>,
    pub layout: Option<ContextLayout>,
    /// Its template knows a setting for how much it thinks
    pub thinking_switch: bool,
    /// Tells two versions under the same name apart
    pub weights: Option<String>,
}

impl Installed {
    /// Finds a model by its LM Studio key and its size on disk.
    pub fn find(key: &str, size_bytes: u64) -> Option<Self> {
        let (folder, sure) = find_folder(&models_dir()?, key, size_bytes)?;
        let mut files = Self::read(folder);
        if !sure {
            // Models of the same name and size are built alike, but not trained alike
            files.weights = None;
        }
        Some(files)
    }

    fn read(folder: PathBuf) -> Self {
        let text = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_default();
        let template = text("chat_template.jinja") + &text("tokenizer_config.json");
        Self {
            state: weights_state(&folder),
            layout: read_json(&folder.join("config.json")).and_then(|config| parse(&config)),
            thinking_switch: ["enable_thinking", "reasoning_effort"].iter().any(|s| template.contains(s)),
            weights: fingerprint(&folder),
            folder,
        }
    }

    pub fn is_current(&self) -> bool {
        weights_state(&self.folder) == self.state
    }
}

fn weight_files(folder: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path());
    let mut files: Vec<_> = files.filter(|f| f.extension().is_some_and(|e| e == "safetensors")).collect();
    files.sort();
    files
}

fn weights_state(folder: &Path) -> Option<(u64, SystemTime)> {
    let files = weight_files(folder).into_iter().filter_map(|f| std::fs::metadata(f).ok());
    let known: Vec<_> = files.filter_map(|m| Some((m.len(), m.modified().ok()?))).collect();
    let newest = known.iter().map(|(_, date)| *date).max()?;
    Some((known.iter().map(|(size, _)| size).sum(), newest))
}

/// A hash of small samples from all over the weights. Reading tens of gigabytes would take too
/// long, and a date also changes when the same model is fetched again. Training changes whole
/// layers, so some of the samples differ.
fn fingerprint(folder: &Path) -> Option<String> {
    const SAMPLES: u64 = 256;
    const LENGTH: usize = 4096;
    let files = weight_files(folder);
    let mut hash = Sha256::new();
    for path in &files {
        let mut file = std::fs::File::open(path).ok()?;
        let size = file.metadata().ok()?.len();
        hash.update(size.to_le_bytes());
        let samples = (SAMPLES / files.len() as u64).max(16);
        for n in 0..samples {
            // Spread out, but not in step with rows of the same size
            let step = size / samples;
            file.seek(SeekFrom::Start(n * step + (n * 7919) % step.max(1))).ok()?;
            let mut sample = Vec::with_capacity(LENGTH);
            Read::by_ref(&mut file).take(LENGTH as u64).read_to_end(&mut sample).ok()?;
            hash.update(&sample);
        }
    }
    let hash = hash.finalize();
    (!files.is_empty()).then(|| hash.iter().take(8).map(|b| format!("{b:02x}")).collect())
}

/// Where a model's files are, or else the folder with all models.
pub fn folder_to_show(key: &str, size_gb: f64) -> Option<PathBuf> {
    let models = models_dir()?;
    let size_bytes = (size_gb * 1024f64.powi(3)) as u64;
    let found = match find_folder(&models, key, size_bytes) {
        Some((folder, sure)) => sure.then_some(folder),
        // GGUF models have no config.json, and their folder can hold several sizes
        None => match named(&model_folders(&models), key).as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        },
    };
    Some(found.unwrap_or(models)).filter(|folder| folder.is_dir())
}

fn simple(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// Models sit in `<publisher>/<repository>`.
fn model_folders(models: &Path) -> Vec<PathBuf> {
    let folders = |dir: &Path| {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries.map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>()
    };
    folders(models).iter().flat_map(|publisher| folders(publisher)).collect()
}

/// The layout of a model that isn't installed, from its published `config.json`, and the longest
/// context it can take.
pub fn of_config(config: &Value) -> (Option<ContextLayout>, Option<u32>) {
    let longest = config.get("text_config").unwrap_or(config).get("max_position_embeddings");
    let longest = longest.and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
    (parse(config), longest.filter(|n| *n > 0))
}

/// Whether LM Studio has all files of a repository on Hugging Face. It lists a model under a name
/// of its own, but keeps the files in `<author>/<repository>`. `size_bytes` is what the weights
/// should take, if that is known.
pub fn is_installed(repository: &str, size_bytes: Option<u64>, quantization: Option<&str>) -> bool {
    models_dir().is_some_and(|models| has_files(&models, repository, size_bytes, quantization))
}

/// `model-00001-of-00002.gguf` is a part of `model`, which has two.
pub fn gguf_part(file: &str) -> Option<(&str, u32)> {
    let (start, of) = file.strip_suffix(".gguf")?.rsplit_once("-of-")?;
    let (model, part) = start.rsplit_once('-')?;
    part.parse::<u32>().ok()?;
    Some((model, of.parse().ok()?))
}

/// Free space on the disk with LM Studio's models, in GB. macOS may be able to clear more.
pub fn free_disk_gb() -> Option<f64> {
    let models = models_dir()?;
    let there = models.ancestors().find(|folder| folder.exists())?;
    let path = std::ffi::CString::new(there.as_os_str().as_encoded_bytes()).ok()?;
    let mut disk = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` ends with a zero byte, and `disk` is only read once the call has filled it
    let disk = unsafe { (libc::statfs(path.as_ptr(), disk.as_mut_ptr()) == 0).then(|| disk.assume_init())? };
    Some(disk.f_bavail as f64 * disk.f_bsize as f64 / 1024f64.powi(3))
}

fn has_files(
    models: &Path,
    repository: &str,
    size_bytes: Option<u64>,
    quantization: Option<&str>,
) -> bool {
    let quantization = quantization.unwrap_or_default().to_lowercase();
    let files = std::fs::read_dir(models.join(repository)).into_iter().flatten().flatten();
    let (mut mlx, mut gguf) = (0, false);
    // How many parts of each model are there, and how many it should have
    let mut parts: HashMap<String, (u32, u32)> = HashMap::new();
    for file in files {
        let name = file.file_name().to_string_lossy().to_lowercase();
        if name.ends_with(".safetensors") {
            mlx += std::fs::metadata(file.path()).map_or(0, |m| m.len());
        }
        if name.ends_with(".gguf") && !name.contains("mmproj") && name.contains(&quantization) {
            match gguf_part(&name) {
                Some((model, of)) => parts.entry(model.to_string()).or_insert((0, of)).0 += 1,
                None => gguf = true,
            }
        }
    }
    // A download that was broken off has only some of the weights. A GGUF repository offers several
    // files, of which LM Studio takes one
    gguf |= parts.values().any(|(there, of)| there >= of);
    gguf || (mlx > 0 && size_bytes.is_none_or(|whole| mlx >= whole / 100 * 95))
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// `~/.lmstudio/models`, unless the user moved LM Studio's folder or its downloads.
fn models_dir() -> Option<PathBuf> {
    let lm_home = lm_home()?;
    Some(moved_models(&lm_home).unwrap_or_else(|| lm_home.join("models")))
}

/// The folder the user moved LM Studio's models to, if it isn't there now.
pub fn missing_models_folder() -> Option<PathBuf> {
    moved_models(&lm_home()?).filter(|folder| !folder.is_dir())
}

fn moved_models(lm_home: &Path) -> Option<PathBuf> {
    let settings = read_json(&lm_home.join("settings.json"))?;
    Some(PathBuf::from(settings.get("downloadsFolder")?.as_str()?))
}

pub(crate) fn lm_home() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let pointer = std::fs::read_to_string(home.join(".lmstudio-home-pointer"));
    Some(pointer.map_or_else(|_| home.join(".lmstudio"), |p| PathBuf::from(p.trim())))
}

/// A model's name without what only says how it is stored, as in "MLX-4bit". LM Studio leaves that
/// out of the keys of its catalogue.
fn bare(name: &str) -> String {
    let storage = |part: &str| {
        let part = part.to_ascii_lowercase();
        matches!(part.as_str(), "mlx" | "gguf" | "bf16" | "fp16" | "dwq")
            || part.strip_suffix("bit").is_some_and(|n| n.parse::<u8>().is_ok())
    };
    let kept: Vec<_> = name.split(['-', '_', ' ']).filter(|part| !storage(part)).collect();
    simple(&kept.join("-"))
}

/// The folders that fit a key best, by name: the same name, else the same apart from how it is
/// stored, else one that contains it. A fine-tune is often named after the model it was made from.
fn named(folders: &[PathBuf], key: &str) -> Vec<PathBuf> {
    let Some(tail) = key.rsplit('/').next().and_then(|tail| tail.split('@').next()) else {
        return Vec::new();
    };
    let steps: [&dyn Fn(&str) -> bool; 3] = [
        &|folder| simple(folder) == simple(tail),
        &|folder| bare(folder) == bare(tail),
        &|folder| simple(folder).contains(&simple(tail)),
    ];
    let fitting = |step: &dyn Fn(&str) -> bool| -> Vec<PathBuf> {
        let fits = |dir: &&PathBuf| step(&dir.file_name().unwrap_or_default().to_string_lossy());
        folders.iter().filter(fits).cloned().collect()
    };
    steps.into_iter().map(fitting).find(|found| !found.is_empty()).unwrap_or_default()
}

/// A model's folder, and whether it can be no other. The key can name another publisher than the
/// folder does, so the folder has to match in name and in size. Quantizations of one model differ
/// in size, but a fine-tune is as large as the model it was made from.
fn find_folder(models: &Path, key: &str, size_bytes: u64) -> Option<(PathBuf, bool)> {
    let within = |share: u64| {
        let fits = move |dir: &PathBuf| {
            let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
            let on_disk: u64 =
                files.filter_map(|f| std::fs::metadata(f.path()).ok()).map(|m| m.len()).sum();
            on_disk.abs_diff(size_bytes) <= size_bytes / share
        };
        let all = model_folders(models).into_iter().filter(|dir| dir.join("config.json").is_file());
        all.filter(fits).collect::<Vec<_>>()
    };
    // LM Studio also counts a few small files kept elsewhere
    let found = named(&within(50), key);
    if let Some(first) = found.first() {
        return Some((first.clone(), found.len() == 1));
    }
    // A model of one's own can have any folder name. Its size alone will do if no other has it
    match within(200).as_slice() {
        [only] => Some((only.clone(), true)),
        _ => None,
    }
}

/// What a layer keeps of the context.
#[derive(Clone, Copy, PartialEq)]
enum Kept {
    All,
    Window,
    /// A small state that doesn't grow; the safety margin covers it
    State,
}

/// Keys and values at two bytes each, times KV heads and head size, for every layer that keeps the
/// whole context. A sliding layer keeps its window and no more.
fn parse(config: &Value) -> Option<ContextLayout> {
    let c = config.get("text_config").unwrap_or(config);
    let n = |key: &str| c.get(key).and_then(Value::as_u64).filter(|n| *n > 0);
    // DeepSeek stores a compressed form, and engines differ in how much of it they keep
    if n("kv_lora_rank").is_some() {
        return None;
    }
    // Files from the internet can say anything. Layers are counted one by one, and the products of
    // these numbers have to stay within 64 bits
    let absurd = |keys: &[&str], most: u64| keys.iter().any(|key| n(key).is_some_and(|n| n > most));
    let passes_too_often = c.pointer("/loop_config/num_passes").and_then(Value::as_u64) > Some(100);
    if absurd(&["num_hidden_layers", "num_attention_heads", "num_key_value_heads", "num_global_key_value_heads", "indexer_kv_heads"], 10_000)
        || absurd(&["head_dim", "hidden_size", "global_head_dim", "indexer_head_dim"], 1_000_000)
        || absurd(&["sliding_window", "sliding_window_size"], 10_000_000)
        || passes_too_often
    {
        return None;
    }
    let layers = n("num_hidden_layers")?;
    let heads = n("num_attention_heads")?;
    let kv_heads = n("num_key_value_heads").unwrap_or(heads);
    let head_dim = n("head_dim").or_else(|| Some(n("hidden_size")? / heads))?;
    let per_layer = 4 * kv_heads * head_dim;
    // Gemma 4 has other heads in its full layers
    let full_head_dim = n("global_head_dim").unwrap_or(head_dim);
    let per_full_layer =
        4 * n("num_global_key_value_heads").unwrap_or(kv_heads) * full_head_dim;
    // With an index the engine only looks at part of the context, and reading grew by 1.6 GB between
    // 2,000 and 90,000 tokens (lmstudio-ai/mlx-engine #389), which is the context itself
    let index = 2 * n("indexer_head_dim").unwrap_or(0) * n("indexer_kv_heads").unwrap_or(1);
    let index_blocks = n("indexer_compress_ratio").map_or(0, |ratio| index / ratio);
    // One layer at a time, so this counts once however many layers there are
    let read = if index > 0 || FAST_HEAD_SIZES.contains(&full_head_dim) {
        0
    } else {
        2 * heads * READ_STEP
    };

    let window = n("sliding_window").or_else(|| n("sliding_window_size"));
    let local = c.get("local_layer_ids").and_then(Value::as_array);
    let kinds = c.get("layer_types").and_then(Value::as_array);
    // One letter for each layer, as in Nemotron
    let letters = c.get("hybrid_override_pattern").and_then(Value::as_str);
    let letters = letters.filter(|l| l.is_ascii() && l.len() as u64 == layers).map(str::as_bytes);
    let kept = |layer: u64| {
        let kept = if let Some(kinds) = kinds.filter(|k| k.len() as u64 == layers) {
            match kinds[layer as usize].as_str() {
                Some("sliding_attention" | "hybrid_sliding") => Kept::Window,
                Some("linear_attention" | "mamba" | "conv") => Kept::State,
                // Unknown kinds count in full, so a mistake can only reserve too much
                _ => Kept::All,
            }
        } else if let Some(letters) = letters {
            match letters[layer as usize] {
                // Mamba, experts and plain layers. Attention is `*`
                b'M' | b'E' | b'-' => Kept::State,
                _ => Kept::All,
            }
        } else if let Some(local) = local {
            match local.iter().any(|id| id.as_u64() == Some(layer)) {
                true => Kept::Window,
                false => Kept::All,
            }
        } else {
            match n("full_attention_interval") {
                Some(every) if (layer + 1) % every != 0 => Kept::State,
                _ => Kept::All,
            }
        };
        if kept == Kept::Window && window.is_none() { Kept::All } else { kept }
    };
    // Some models run their middle layers several times, each time with a context of its own
    let looped = |key: &str| c.pointer(&format!("/loop_config/{key}")).and_then(Value::as_u64);
    let passes = |layer: u64| match (looped("core_start"), looped("core_end"), looped("num_passes")) {
        (Some(from), Some(to), Some(times)) if (from..to).contains(&layer) => times.max(1),
        _ => 1,
    };
    let count = |wanted: Kept| -> u64 {
        (0..layers).filter(|&l| kept(l) == wanted).map(passes).sum()
    };
    let (full, sliding) = (count(Kept::All), count(Kept::Window));
    if full == 0 {
        return None;
    }
    Some(ContextLayout {
        bytes_per_token: u32::try_from(full * (per_full_layer + index + index_blocks)).ok()?,
        fixed_bytes: (sliding * per_layer).checked_mul(window.unwrap_or(0))?,
        read_bytes_per_token: u32::try_from(read).ok()?,
        pile_bytes_per_token: u32::try_from(full * index * INDEX_PILE).ok()?,
        one_job: index == 0 && count(Kept::State) > 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn has_files(models: &Path, repository: &str, size_bytes: Option<u64>) -> bool {
        super::has_files(models, repository, size_bytes, None)
    }

    fn kinds(full: usize, other: &str, others: usize) -> Vec<String> {
        let mut all = vec!["full_attention".to_string(); full];
        all.resize(full + others, other.to_string());
        all
    }

    /// Fields copied from the published configs.
    #[test]
    fn a_new_version_of_a_model_is_noticed() {
        let folder = std::env::temp_dir().join(format!("glassroom_weights_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let weights = folder.join("model.safetensors");
        let mut bytes: Vec<u8> = (0..3_000_000u32).map(|n| (n * 31 % 251) as u8).collect();
        std::fs::write(&weights, &bytes).unwrap();
        std::fs::write(folder.join("chat_template.jinja"), "{% if enable_thinking %}").unwrap();
        let first = Installed::read(folder.clone());
        assert!(first.thinking_switch && first.is_current() && first.weights.is_some());

        // The same files fetched again are the same version
        let date = SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&weights).unwrap().set_modified(date).unwrap();
        assert!(!first.is_current());
        assert_eq!(Installed::read(folder.clone()).weights, first.weights);

        // A tune has the same size, and only some of its layers changed
        bytes[1_000_000..1_400_000].iter_mut().for_each(|b| *b ^= 1);
        std::fs::write(&weights, &bytes).unwrap();
        std::fs::write(folder.join("chat_template.jinja"), "{{ messages }}").unwrap();
        let second = Installed::read(folder.clone());
        assert!(!first.is_current() && !second.thinking_switch);
        assert_ne!(second.weights, first.weights);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn published_configs_give_their_real_context_memory() {
        let glimmer = json!({"model_type": "muse_glimmer", "text_config": {
            "head_dim": 128, "hidden_size": 6656, "num_attention_heads": 32,
            "num_hidden_layers": 52, "num_key_value_heads": 2, "sliding_window": 2048,
            "layer_types": kinds(13, "sliding_attention", 39)}});
        let layout = parse(&glimmer).unwrap();
        assert_eq!((layout.bytes_per_token, layout.read_bytes_per_token), (13_312, 0));
        assert!(!layout.one_job);
        let gb = (layout.bytes_per_token as u64 * 65_536 + layout.fixed_bytes) as f64 / 1024f64.powi(3);
        assert!((0.8..1.1).contains(&gb), "got {gb}");

        let mut nemotron = json!({
            "head_dim": 128, "hidden_size": 2688, "num_attention_heads": 32,
            "num_hidden_layers": 52, "num_key_value_heads": 2,
            "hybrid_override_pattern": "MEMEM*EMEMEM*EMEMEM*EMEMEM*EMEMEM*EMEMEMEM*EMEMEMEME"});
        let layout = parse(&nemotron).unwrap();
        assert_eq!((layout.bytes_per_token, layout.one_job), (6 * 1024, true));
        // A pattern for another number of layers says nothing about these
        nemotron["num_hidden_layers"] = 51.into();
        assert_eq!(parse(&nemotron).unwrap().bytes_per_token, 51 * 1024);

        let qwen4 = json!({"text_config": {
            "head_dim": 256, "hidden_size": 2048, "num_attention_heads": 16,
            "num_hidden_layers": 40, "num_key_value_heads": 2,
            "indexer_head_dim": 128, "indexer_kv_heads": 1, "indexer_compress_ratio": 4,
            "layer_types": kinds(10, "linear_attention", 30)}});
        let layout = parse(&qwen4).unwrap();
        // The context itself, its index, and the index of blocks
        assert_eq!(layout.bytes_per_token, 20_480 + 2_560 + 640);
        assert_eq!((layout.fixed_bytes, layout.read_bytes_per_token), (0, 0));
        assert!(!layout.one_job, "it has an index");
        let pile = |jobs: u64| {
            (jobs * (jobs + 1) * layout.pile_bytes_per_token as u64 * 48_000) as f64 / 1e9
        };
        for (jobs, estimated) in [(1, 2.0), (2, 6.0), (3, 12.0), (4, 22.0)] {
            assert!((pile(jobs) / estimated - 1.0).abs() < 0.15, "{jobs}: {}", pile(jobs));
        }

        // Only an interval instead of a list
        let next = json!({"head_dim": 256, "num_attention_heads": 16, "num_hidden_layers": 48,
            "num_key_value_heads": 2, "full_attention_interval": 4});
        let layout = parse(&next).unwrap();
        assert_eq!((layout.bytes_per_token, layout.one_job), (12 * 2_048, true));

        // The numbers of the layers with a window, and middle layers that run twice
        let looped = |times: u64| {
            json!({"text_config": {"head_dim": 128, "num_attention_heads": 48,
                "num_hidden_layers": 12, "num_key_value_heads": 8, "sliding_window_size": 1024,
                "local_layer_ids": [0, 1, 2, 3, 4, 6, 7, 8, 9, 10],
                "loop_config": {"core_start": 6, "core_end": 12, "num_passes": times}}})
        };
        let (once, twice) = (parse(&looped(1)).unwrap(), parse(&looped(2)).unwrap());
        assert_eq!((once.bytes_per_token, once.fixed_bytes), (2 * 4096, 10 * 4096 * 1024));
        assert_eq!((twice.bytes_per_token, twice.fixed_bytes), (3 * 4096, 15 * 4096 * 1024));

        let gemma4 = json!({"text_config": {
            "head_dim": 256, "global_head_dim": 512, "num_attention_heads": 32,
            "num_hidden_layers": 60, "num_key_value_heads": 16, "num_global_key_value_heads": 4,
            "sliding_window": 1024, "layer_types": kinds(10, "sliding_attention", 50)}});
        let expected = ContextLayout {
            bytes_per_token: 81_920,
            fixed_bytes: 50 * 16_384 * 1024,
            read_bytes_per_token: 131_072,
            pile_bytes_per_token: 0,
            one_job: false,
        };
        assert_eq!(parse(&gemma4), Some(expected));

        let qwen3 = json!({"head_dim": 128, "hidden_size": 5120, "num_attention_heads": 64,
            "num_hidden_layers": 64, "num_key_value_heads": 8, "sliding_window": null});
        assert_eq!(parse(&qwen3).unwrap().bytes_per_token, 262_144);
    }

    #[test]
    fn unclear_layouts_never_reserve_too_little() {
        let base = |types: Value| {
            json!({"head_dim": 64, "num_attention_heads": 8, "num_hidden_layers": 4,
                "num_key_value_heads": 2, "layer_types": types})
        };
        let all_full = 4 * 4 * 2 * 64;
        // A window without a size, a new kind of layer, a list of the wrong length
        for types in [
            json!(kinds(1, "sliding_attention", 3)),
            json!(kinds(1, "something_new", 3)),
            json!(kinds(1, "linear_attention", 1)),
        ] {
            assert_eq!(parse(&base(types)).unwrap().bytes_per_token, all_full);
        }
        // DeepSeek, and files that aren't a model's
        let latent = json!({"num_hidden_layers": 61, "num_attention_heads": 128, "kv_lora_rank": 512});
        assert_eq!(parse(&latent), None);
        assert_eq!(parse(&json!({})), None);
    }

    #[test]
    fn a_folder_on_a_drive_that_is_not_connected_is_noticed() {
        let lm_home = std::env::temp_dir().join(format!("glassroom_{}", uuid::Uuid::new_v4()));
        let drive = lm_home.join("drive");
        std::fs::create_dir_all(&drive).unwrap();
        assert_eq!(moved_models(&lm_home), None, "never moved");
        let settings = json!({ "downloadsFolder": drive }).to_string();
        std::fs::write(lm_home.join("settings.json"), settings).unwrap();
        assert_eq!(moved_models(&lm_home).filter(|folder| !folder.is_dir()), None);
        std::fs::remove_dir(&drive).unwrap();
        assert_eq!(moved_models(&lm_home).filter(|folder| !folder.is_dir()), Some(drive));
        let _ = std::fs::remove_dir_all(&lm_home);
    }

    #[test]
    fn a_model_of_the_shop_is_known_by_its_files() {
        let root = std::env::temp_dir().join(format!("glassroom_{}", uuid::Uuid::new_v4()));
        let id = "lmstudio-community/Qwen4-35B-A3B-MLX-4bit";
        assert!(!has_files(&root, id, None));
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        assert!(!has_files(&root, id, None), "no weights yet");
        std::fs::write(dir.join("model-00001-of-00002.safetensors"), vec![0; 5_000]).unwrap();
        assert!(!has_files(&root, id, Some(10_000)), "half of them");
        std::fs::write(dir.join("model-00002-of-00002.safetensors"), vec![0; 4_900]).unwrap();
        assert!(has_files(&root, id, Some(10_000)) && has_files(&root, id, None));

        let gguf = root.join("someone/Model-GGUF");
        std::fs::create_dir_all(&gguf).unwrap();
        std::fs::write(gguf.join("mmproj-model.gguf"), "x").unwrap();
        assert!(!has_files(&root, "someone/Model-GGUF", Some(10_000)), "only its eyes");
        std::fs::write(gguf.join("Model-Q4_K_M.gguf"), "x").unwrap();
        assert!(has_files(&root, "someone/Model-GGUF", Some(10_000)));
        let one = |quantization| super::has_files(&root, "someone/Model-GGUF", None, Some(quantization));
        assert!(one("Q4_K_M") && !one("Q8_0"), "another file of the same repository");

        let large = root.join("someone/Large-GGUF");
        std::fs::create_dir_all(&large).unwrap();
        std::fs::write(large.join("Large-Q4_K_M-00001-of-00002.gguf"), "x").unwrap();
        assert!(!has_files(&root, "someone/Large-GGUF", None), "the second part is missing");
        std::fs::write(large.join("Large-Q4_K_M-00002-of-00002.gguf"), "x").unwrap();
        assert!(has_files(&root, "someone/Large-GGUF", None));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_folder_is_found_by_name_and_size() {
        let root = std::env::temp_dir().join(format!("glassroom_{}", uuid::Uuid::new_v4()));
        for (repo, size) in [("Qwen4-35B-A3B-MLX-4bit", 5_000), ("Qwen4-35B-A3B-MLX-8bit", 9_000)] {
            let dir = root.join("lmstudio-community").join(repo);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("config.json"), "{}").unwrap();
            std::fs::write(dir.join("model.safetensors"), vec![0; size]).unwrap();
        }
        let find = |key: &str, size| {
            find_folder(&root, key, size).map(|(p, _)| p.file_name().unwrap().to_string_lossy().to_string())
        };
        assert_eq!(find("qwen/qwen4-35b-a3b", 9_050).as_deref(), Some("Qwen4-35B-A3B-MLX-8bit"));
        assert_eq!(find("qwen4-35b-a3b@4bit", 5_002).as_deref(), Some("Qwen4-35B-A3B-MLX-4bit"));
        assert_eq!(find("qwen/qwen4-35b-a3b", 7_000), None);
        // Under another name only if it is the one model of that size
        assert_eq!(find("my-tuned-model", 5_002).as_deref(), Some("Qwen4-35B-A3B-MLX-4bit"));
        assert_eq!(find("my-tuned-model", 5_080), None);
        let twin = root.join("me").join("other");
        std::fs::create_dir_all(&twin).unwrap();
        std::fs::write(twin.join("config.json"), "{}").unwrap();
        std::fs::write(twin.join("model.safetensors"), vec![0; 5_000]).unwrap();
        assert_eq!(find("my-tuned-model", 5_002), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_config_with_absurd_numbers_is_refused_at_once() {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let config = json!({"num_hidden_layers": u64::MAX, "num_attention_heads": 8, "head_dim": 64,
                "full_attention_interval": 4});
            let _ = done.send(parse(&config).is_none());
        });
        let refused = wait.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(refused.ok(), Some(true), "it counts every layer one by one, or accepts them");
        let wide = json!({"num_hidden_layers": 9_000, "num_attention_heads": 9_000, "head_dim": 900_000,
            "sliding_window": 9_000_000, "layer_types": vec!["sliding_attention"; 9_000]});
        assert_eq!(parse(&wide), None);
    }

    #[test]
    fn a_tune_is_not_taken_for_the_model_it_was_made_from() {
        let root = std::env::temp_dir().join(format!("glassroom_{}", uuid::Uuid::new_v4()));
        let all = [
            ("lmstudio-community/Muse-Glimmer-1.5-30B-MLX-4bit", "meta/muse-glimmer-1.5-30b"),
            ("me/Muse-Glimmer-1.5-30B-notes-MLX-4bit", "muse-glimmer-1.5-30b-notes-mlx"),
            ("me/glimmer-notes-v1", "glimmer-notes-v1"),
            ("me/glimmer-notes-v10", "glimmer-notes-v10"),
        ];
        for (n, (folder, _)) in all.iter().enumerate() {
            let dir = root.join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("config.json"), "{}").unwrap();
            // Two pairs: a tune is as large as what it was made from
            std::fs::write(dir.join("model.safetensors"), vec![0; if n < 2 { 5_000 } else { 9_000 }]).unwrap();
        }
        for (folder, key) in all {
            let size = if folder.contains("Muse") { 5_002 } else { 9_002 };
            assert_eq!(find_folder(&root, key, size), Some((root.join(folder), true)), "{key}");
        }
        // Two copies of one model: either says how it is built, neither is surely the one
        let twin = root.join("me/Muse-Glimmer-1.5-30B-4bit");
        std::fs::create_dir_all(&twin).unwrap();
        std::fs::write(twin.join("config.json"), "{}").unwrap();
        std::fs::write(twin.join("model.safetensors"), vec![0; 5_000]).unwrap();
        assert!(find_folder(&root, "meta/muse-glimmer-1.5-30b", 5_002).is_some_and(|(_, sure)| !sure));
        let _ = std::fs::remove_dir_all(&root);
    }
}
