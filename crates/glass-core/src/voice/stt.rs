use crate::config::AppConfig;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use super::download::{download_file, Expect};
use std::path::PathBuf;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// Longest recording. Listening stops by itself after this, so nothing said is silently lost.
pub const MAX_CAPTURE: std::time::Duration = std::time::Duration::from_secs(60);

pub enum SttCommand {
    StartCapture {
        reply: oneshot::Sender<Result<(), String>>,
    },
    StopAndTranscribe {
        model_filename: String,
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// Closes the microphone and throws the recording away
    Cancel,
    Shutdown,
}

pub struct SttWorker {
    tx: SyncSender<SttCommand>,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl SttWorker {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::sync_channel::<SttCommand>(16);
        let handle = std::thread::Builder::new()
            .name("glass-voice-stt".to_string())
            .spawn(move || {
                run_stt_thread(rx);
            })
            .expect("spawn glass-voice-stt thread");

        Self {
            tx,
            handle: Mutex::new(Some(handle)),
        }
    }

    pub fn resolve_whisper_model(filename: &str) -> Option<PathBuf> {
        let mut candidates = vec![AppConfig::app_support_dir().join("models").join(filename)];
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".cache").join("whisper").join(filename));
            candidates.push(home.join(".cache").join("glassroom").join(filename));
        }
        candidates.into_iter().find(|p| p.is_file())
    }

    pub async fn start_capture(&self) -> Result<(), String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(SttCommand::StartCapture { reply: reply_tx })
            .map_err(|_| "STT thread unavailable".to_string())?;
        reply_rx
            .await
            .map_err(|_| "STT thread dropped response".to_string())?
    }

    pub async fn stop_and_transcribe(&self, model_filename: String) -> Result<String, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(SttCommand::StopAndTranscribe {
                model_filename,
                reply: reply_tx,
            })
            .map_err(|_| "STT thread unavailable".to_string())?;
        reply_rx
            .await
            .map_err(|_| "STT thread dropped response".to_string())?
    }

    pub fn cancel_capture(&self) {
        let _ = self.tx.try_send(SttCommand::Cancel);
    }

    pub fn signal_shutdown(&self) {
        let _ = self.tx.try_send(SttCommand::Shutdown);
    }

    pub fn take_handle(&self) -> Option<std::thread::JoinHandle<()>> {
        self.handle.lock().ok().and_then(|mut g| g.take())
    }

    pub fn shutdown(&self) {
        self.signal_shutdown();
        if let Some(h) = self.take_handle() {
            let _ = h.join();
        }
    }
}

/// Fetches a GGML Whisper model from the whisper.cpp repository on Hugging Face.
pub async fn download_whisper_model(
    filename: &str,
    on_progress: impl FnMut(u64, u64),
) -> anyhow::Result<u64> {
    let valid = filename.starts_with("ggml-")
        && filename.ends_with(".bin")
        && filename
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !valid {
        return Err(anyhow::anyhow!(
            "`{filename}` is not a Whisper GGML file name"
        ));
    }
    download_file(
        &format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{filename}"),
        &AppConfig::app_support_dir().join("models").join(filename),
        // GGML files start with the magic number 0x67676d6c, little-endian
        Expect::Magic(b"lmgg"),
        on_progress,
    )
    .await
}

fn run_stt_thread(rx: mpsc::Receiver<SttCommand>) {
    let mut _active_stream: Option<cpal::Stream> = None;
    let mut captured_samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let mut captured_rate: u32 = 16_000;
    let mut cached_ctx: Option<(PathBuf, WhisperContext)> = None;

    while let Ok(cmd) = rx.recv() {
        match cmd {
            SttCommand::StartCapture { reply } => {
                // Drop any previous stream first
                _active_stream = None;
                let samples = Arc::new(Mutex::new(Vec::<f32>::with_capacity(16_000 * 10)));
                let res = start_cpal_capture(Arc::clone(&samples));
                match res {
                    Ok((stream, sample_rate)) => {
                        _active_stream = Some(stream);
                        captured_samples = samples;
                        captured_rate = sample_rate;
                        let _ = reply.send(Ok(()));
                    }
                    Err(err) => {
                        let _ = reply.send(Err(err));
                    }
                }
            }
            SttCommand::StopAndTranscribe {
                model_filename,
                reply,
            } => {
                // Stop audio capture immediately
                _active_stream = None;
                let raw_pcm = captured_samples
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();

                if raw_pcm.len() < 1600 {
                    let _ = reply.send(Err(
                        "No speech captured (hold Push-to-Talk briefly or type a directive in the popover)."
                            .to_string(),
                    ));
                    continue;
                }

                let pcm_16k = resample_to_16k(&raw_pcm, captured_rate);
                let Some(model_path) = SttWorker::resolve_whisper_model(&model_filename) else {
                    let _ = reply.send(Err(format!(
                        "Whisper model `{model_filename}` is not installed. Use Download in Settings > Voice, or type your request in the Voice popover."
                    )));
                    continue;
                };

                let transcript =
                    transcribe_with_whisper(&mut cached_ctx, &model_path, &pcm_16k);
                let _ = reply.send(transcript);
            }
            SttCommand::Cancel => {
                _active_stream = None;
                captured_samples = Arc::default();
            }
            SttCommand::Shutdown => {
                _active_stream = None;
                break;
            }
        }
    }
}

fn start_cpal_capture(
    sink_buf: Arc<Mutex<Vec<f32>>>,
) -> Result<(cpal::Stream, u32), String> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| "No default macOS microphone input device available".to_string())?;
    let config = device
        .default_input_config()
        .map_err(|e| format!("Failed to inspect input config: {e}"))?;

    let channels = config.channels() as usize;
    let sample_rate = config.sample_rate().0;
    // The Voice Director stops at this length too; the cap only guards against running past it
    let max_samples = sample_rate as usize * MAX_CAPTURE.as_secs() as usize;
    let err_fn = |err| tracing::warn!("cpal input stream error: {err}");

    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device
            .build_input_stream(
                &config.into(),
                move |data: &[f32], _| {
                    // Use non-blocking try_lock inside real-time CoreAudio callback
                    if let Ok(mut guard) = sink_buf.try_lock() {
                        for frame in data.chunks(channels.max(1)) {
                            if guard.len() >= max_samples {
                                break;
                            }
                            let mono = frame.iter().copied().sum::<f32>() / (frame.len().max(1) as f32);
                            guard.push(mono);
                        }
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed to build f32 input stream: {e}"))?,
        cpal::SampleFormat::I16 => device
            .build_input_stream(
                &config.into(),
                move |data: &[i16], _| {
                    if let Ok(mut guard) = sink_buf.try_lock() {
                        for frame in data.chunks(channels.max(1)) {
                            if guard.len() >= max_samples {
                                break;
                            }
                            let mono = frame
                                .iter()
                                .map(|&s| s as f32 / i16::MAX as f32)
                                .sum::<f32>()
                                / (frame.len().max(1) as f32);
                            guard.push(mono);
                        }
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed to build i16 input stream: {e}"))?,
        other => return Err(format!("Unsupported input sample format: {other:?}")),
    };

    stream
        .play()
        .map_err(|e| format!("Failed to start CoreAudio mic capture: {e}"))?;
    Ok((stream, sample_rate))
}

fn resample_to_16k(input: &[f32], src_rate: u32) -> Vec<f32> {
    if src_rate == 16_000 || src_rate == 0 || input.is_empty() {
        return input.to_vec();
    }
    let ratio = src_rate as f64 / 16_000.0;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let s0 = input.get(idx).copied().unwrap_or(0.0);
        let s1 = input.get(idx + 1).copied().unwrap_or(s0);
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

fn transcribe_with_whisper(
    cached: &mut Option<(PathBuf, WhisperContext)>,
    model_path: &PathBuf,
    pcm_16k: &[f32],
) -> Result<String, String> {
    let needs_reload = cached
        .as_ref()
        .map(|(p, _)| p != model_path)
        .unwrap_or(true);
    if needs_reload {
        let mut ctx_params = WhisperContextParameters::default();
        ctx_params.use_gpu(true);
        let path_str = model_path
            .to_str()
            .ok_or_else(|| "Invalid UTF-8 model path".to_string())?;
        let ctx = WhisperContext::new_with_params(path_str, ctx_params)
            .map_err(|e| format!("Failed to load Whisper Metal model: {e}"))?;
        *cached = Some((model_path.clone(), ctx));
    }

    let (_, ctx) = cached.as_ref().expect("cached whisper context");
    let mut state = ctx
        .create_state()
        .map_err(|e| format!("Failed to create whisper state: {e}"))?;

    // Cap Whisper threads to min(cores, 4) to protect 60-120 FPS UI pacing
    let max_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(4) as i32;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_n_threads(max_threads);
    params.set_language(Some("en"));
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);

    state
        .full(params, pcm_16k)
        .map_err(|e| format!("Whisper inference error: {e}"))?;

    let mut out = String::new();
    for seg in state.as_iter() {
        if let Ok(text) = seg.to_str_lossy() {
            out.push_str(&text);
        }
    }
    Ok(out.trim().to_string())
}
