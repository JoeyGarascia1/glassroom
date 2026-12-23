//! Model sizing rules shared by the memory guardrail and the UI badges.
//!
//! LM Studio's `lms load --estimate-only` was tried first, but for MLX models it reports the same
//! figure at 8K and 32K context, so it can't be used to budget the KV cache.

/// KV-cache bytes per token = 2 (K and V) x layers x KV heads x head size x 2 bytes (fp16).
/// Values come from published configs of common models in each size class.
pub fn kv_bytes_per_token(params_b: f64, is_moe: bool) -> u32 {
    if is_moe {
        // Mixture-of-experts models are wide rather than deep, so they cache less per token.
        return match params_b {
            p if p < 25.0 => 65_536,
            p if p < 60.0 => 98_304,
            p if p < 130.0 => 188_416,
            _ => 249_856,
        };
    }
    match params_b {
        p if p < 0.6 => 24_576,
        p if p < 2.5 => 65_536,
        p if p < 10.0 => 147_456,
        p if p < 28.0 => 163_840,
        p if p < 50.0 => 262_144,
        p if p < 90.0 => 327_680,
        _ => 360_448,
    }
}

/// Published figures for models the size classes get wrong. gpt-oss has 8 KV heads of 64 in 36 or
/// 24 layers, far less than other models its size.
pub fn known_kv_bytes_per_token(name: &str, params_b: f64) -> Option<u32> {
    let gpt_oss = name.contains("gpt-oss") || name.contains("gpt_oss");
    gpt_oss.then_some(if params_b > 60.0 { 73_728 } else { 49_152 })
}

/// Reads the total size from names like `qwen3-32b` or `qwen3-30b-a3b` (largest `<n>b` token wins).
pub fn params_from_name(name: &str) -> Option<f64> {
    name.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .filter_map(|tok| tok.strip_suffix('b'))
        .filter_map(|n| n.parse::<f64>().ok())
        .filter(|n| (0.1..2000.0).contains(n))
        .fold(None, |best: Option<f64>, n| {
            Some(best.map_or(n, |b| b.max(n)))
        })
}

/// Falls back to weights-on-disk divided by the bits each weight takes.
pub fn params_from_size(size_gb: f64, quantization: &str) -> f64 {
    let bits = quantization
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|d| d.parse::<f64>().ok())
        .find(|b| (2.0..=32.0).contains(b))
        .unwrap_or(4.0);
    (size_gb * 1.0737 * 8.0 / (bits + 0.5)).max(0.1)
}

/// Room for what an engine needs besides the live contexts: buffers, and what it keeps of earlier
/// prompts. MLX took 1.1 GB to read a prompt with a model of only 0.6 GB; a model smaller than that
/// gets twice its size. Whether 5% is enough for a large model has to be measured on one.
pub fn work_bytes(size_gb: f64, mlx: bool) -> u64 {
    let least = if mlx { (size_gb * 2.0).clamp(0.1, 1.1) } else { 0.1 };
    ((size_gb * 0.05).clamp(least, 3.0) * 1024f64.powi(3)) as u64
}

/// Share of parameters active per token, e.g. `30b-a3b` gives 0.1.
pub fn active_param_ratio(name: &str, params_b: f64) -> f32 {
    let active = name
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .filter_map(|tok| tok.strip_prefix('a')?.strip_suffix('b'))
        .find_map(|n| n.parse::<f64>().ok());
    if let Some(a) = active {
        return ((a / params_b.max(0.1)) as f32).clamp(0.02, 1.0);
    }
    if name.contains("gpt-oss") || name.contains("gpt_oss") {
        return if params_b > 60.0 { 0.05 } else { 0.18 };
    }
    if name.contains("moe") || name.contains("mixtral") {
        return 0.16;
    }
    1.0
}

/// Parses LM Studio's `params_string` ("4B", "1.7B", "270M", "8x7B"). In "26B-A4B" the first part
/// is the total and the second is what runs per token, which `active_param_ratio` reads.
pub fn parse_params_string(raw: &str) -> Option<f64> {
    let lower = raw.trim().to_lowercase();
    let s = lower.split('-').next()?;
    let (num, scale) = if let Some(n) = s.strip_suffix('b') {
        (n, 1.0)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 0.001)
    } else {
        return None;
    };
    let value = match num.split_once('x') {
        Some((a, b)) => a.trim().parse::<f64>().ok()? * b.trim().parse::<f64>().ok()?,
        None => num.trim().parse::<f64>().ok()?,
    };
    Some(value * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_32b_at_32k_needs_about_8_gb() {
        let gb = kv_bytes_per_token(32.0, false) as f64 * 32768.0 / 1024f64.powi(3);
        assert!((7.0..9.0).contains(&gb), "got {gb}");
    }

    #[test]
    fn gpt_oss_uses_its_published_figures() {
        assert_eq!(known_kv_bytes_per_token("openai/gpt-oss-120b", 120.0), Some(73_728));
        assert_eq!(known_kv_bytes_per_token("openai/gpt-oss-20b", 20.0), Some(49_152));
        assert_eq!(known_kv_bytes_per_token("qwen/qwen3-32b", 32.0), None);
    }

    #[test]
    fn names_and_param_strings() {
        assert_eq!(params_from_name("qwen/qwen3-30b-a3b-2507"), Some(30.0));
        assert_eq!(params_from_name("qwen/qwen3-1.7b"), Some(1.7));
        assert_eq!(params_from_name("mistral-large"), None);
        assert_eq!(parse_params_string("4B"), Some(4.0));
        assert_eq!(parse_params_string("8x7B"), Some(56.0));
        assert_eq!(parse_params_string("26B-A4B"), Some(26.0));
        assert_eq!(parse_params_string("E4B"), None);
        assert!((parse_params_string("270M").unwrap() - 0.27).abs() < 1e-9);
        assert!((active_param_ratio("qwen3-30b-a3b", 30.0) - 0.1).abs() < 1e-6);
        assert_eq!(active_param_ratio("qwen3-32b", 32.0), 1.0);
    }
}
