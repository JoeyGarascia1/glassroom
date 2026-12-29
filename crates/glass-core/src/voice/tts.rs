use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, OutputStreamHandle, Sink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use super::download::{Expect, download_file};

/// The files of the Kokoro speech voice with their published SHA-256 and size in bytes.
/// `kokoro-micro` would fetch them itself on the first spoken phrase, 350 MB without asking and
/// without checking them, so it is only started once both are here.
const VOICE_FILES: [(&str, &str, u64); 2] = [
    (
        "0.onnx",
        "7d5df8ecf7d4b1878015a32686053fd0eebe2bc377234608764cc0ef3636a6c5",
        325_532_387,
    ),
    (
        "0.bin",
        "bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d",
        28_214_398,
    ),
];

/// How long the sound output stays open after the last word. An open output keeps the audio
/// hardware and one processor thread busy even in silence.
const IDLE_CLOSE: Duration = Duration::from_secs(2);
/// How often to look whether the last word has been spoken.
const END_CHECK: Duration = Duration::from_millis(100);

/// Where `kokoro-micro` looks for its files.
fn voice_dir() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".cache").join("k"))
}

pub fn voice_model_present() -> bool {
    voice_dir().is_some_and(|dir| {
        VOICE_FILES
            .iter()
            .all(|(name, _, size)| dir.join(name).metadata().is_ok_and(|m| m.len() == *size))
    })
}

pub async fn download_voice_model(mut on_progress: impl FnMut(u64, u64)) -> anyhow::Result<u64> {
    let dir = voice_dir().ok_or_else(|| anyhow::anyhow!("No home folder"))?;
    let total = VOICE_FILES.iter().map(|(_, _, size)| size).sum();
    let mut before = 0;
    for (name, sha256, size) in VOICE_FILES {
        let path = dir.join(name);
        if !path.metadata().is_ok_and(|m| m.len() == size) {
            let url = format!("https://github.com/8b-is/kokoro-tiny/raw/main/models/{name}");
            download_file(&url, &path, Expect::Sha256(sha256), |done, _| {
                on_progress(before + done, total)
            })
            .await?;
        }
        before += size;
    }
    Ok(total)
}

pub enum TtsCommand {
    Speak {
        text: String,
        voice: String,
        interrupt: bool,
        /// `Signals::stops` when it was asked for
        stops: u64,
    },
    Stop,
    Shutdown,
}

struct Signals {
    muted: AtomicBool,
    /// Goes up with every stop. Preparing a phrase takes a moment, and one that was asked for
    /// before the stop must not be heard after it.
    stops: AtomicU64,
    /// From the start of preparing a phrase until its last word
    speaking: watch::Sender<bool>,
    /// What is playing. The voice's own thread may be busy with the next sentence, so a stop goes
    /// straight to the sound
    playing: Mutex<Option<Arc<Sink>>>,
    /// How often something was to be said
    #[cfg(test)]
    asked: AtomicU64,
}

impl Signals {
    fn set_speaking(&self, on: bool) {
        self.speaking.send_if_modified(|was| std::mem::replace(was, on) != on);
    }

    fn may_speak(&self, stops: u64) -> bool {
        !self.muted.load(Ordering::SeqCst) && self.stops.load(Ordering::SeqCst) == stops
    }

    fn set_playing(&self, sink: Option<Arc<Sink>>) {
        *self.playing.lock().unwrap_or_else(|held| held.into_inner()) = sink;
    }

    fn silence(&self) {
        if let Some(sink) = self.playing.lock().unwrap_or_else(|held| held.into_inner()).take() {
            sink.stop();
        }
    }
}

pub struct TtsWorker {
    tx: SyncSender<TtsCommand>,
    signals: Arc<Signals>,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl TtsWorker {
    pub fn spawn(audio_enabled: bool) -> Self {
        let (tx, rx) = mpsc::sync_channel::<TtsCommand>(32);
        let signals = Arc::new(Signals {
            muted: AtomicBool::new(false),
            stops: AtomicU64::new(0),
            speaking: watch::Sender::new(false),
            playing: Mutex::new(None),
            #[cfg(test)]
            asked: AtomicU64::new(0),
        });

        let signals_bg = Arc::clone(&signals);

        let handle = std::thread::Builder::new()
            .name("glass-voice-tts".to_string())
            .spawn(move || {
                run_tts_thread(rx, &signals_bg, audio_enabled);
            })
            .expect("spawn glass-voice-tts thread");

        Self {
            tx,
            signals,
            handle: Mutex::new(Some(handle)),
        }
    }

    pub fn speak(&self, text: impl Into<String>, interrupt: bool) {
        if self.is_muted() {
            return;
        }
        #[cfg(test)]
        self.signals.asked.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.try_send(TtsCommand::Speak {
            text: text.into(),
            voice: "af_sky".to_string(),
            interrupt,
            stops: self.signals.stops.load(Ordering::SeqCst),
        });
    }

    pub fn stop(&self) {
        self.signals.stops.fetch_add(1, Ordering::SeqCst);
        self.signals.silence();
        self.signals.set_speaking(false);
        let _ = self.tx.try_send(TtsCommand::Stop);
    }

    pub fn set_muted(&self, muted: bool) {
        self.signals.muted.store(muted, Ordering::SeqCst);
        if muted {
            self.stop();
        }
    }

    pub fn is_muted(&self) -> bool {
        self.signals.muted.load(Ordering::SeqCst)
    }

    pub fn is_speaking(&self) -> bool {
        *self.signals.speaking.borrow()
    }

    /// Changes whenever it starts or stops speaking.
    pub fn watch_speaking(&self) -> watch::Receiver<bool> {
        self.signals.speaking.subscribe()
    }

    #[cfg(test)]
    pub fn pretend_speaking(&self) {
        self.signals.set_speaking(true);
    }

    #[cfg(test)]
    pub fn asked(&self) -> u64 {
        self.signals.asked.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn may_speak(&self, stops: u64) -> bool {
        self.signals.may_speak(stops)
    }

    pub fn signal_shutdown(&self) {
        let _ = self.tx.try_send(TtsCommand::Shutdown);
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

/// An open sound output. Everything stops playing when it is dropped.
struct Output {
    _stream: OutputStream,
    handle: OutputStreamHandle,
    sink: Arc<Sink>,
}

fn open_output() -> Option<Output> {
    let (stream, handle) = OutputStream::try_default().ok()?;
    let sink = Arc::new(Sink::try_new(&handle).ok()?);
    Some(Output {
        _stream: stream,
        handle,
        sink,
    })
}

fn run_tts_thread(rx: mpsc::Receiver<TtsCommand>, signals: &Signals, audio_enabled: bool) {
    // Dedicated single-threaded Tokio runtime isolated on the TTS OS thread for kokoro-micro init
    let local_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok();
    let mut kokoro: Option<kokoro_micro::TtsEngine> = None;
    let mut kokoro_failed = false;
    let mut output: Option<Output> = None;

    loop {
        let next = match &output {
            Some(_) if *signals.speaking.borrow() => rx.recv_timeout(END_CHECK),
            Some(_) => rx.recv_timeout(IDLE_CLOSE),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let cmd = match next {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Timeout) => {
                if output.as_ref().is_some_and(|o| o.sink.empty()) {
                    if *signals.speaking.borrow() {
                        signals.set_speaking(false);
                    } else {
                        output = None;
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match cmd {
            TtsCommand::Speak {
                text,
                voice,
                interrupt,
                stops,
            } => {
                if !signals.may_speak(stops) || !audio_enabled || text.trim().is_empty() {
                    continue;
                }
                if interrupt {
                    if let Some(o) = output.as_mut() {
                        o.sink.stop();
                        if let Ok(fresh) = Sink::try_new(&o.handle) {
                            o.sink = Arc::new(fresh);
                        }
                    }
                }

                // Loaded on the first spoken phrase, so opening the app stays instant
                if kokoro.is_none() && !kokoro_failed && voice_model_present() {
                    signals.set_speaking(true);
                    if let Some(rt) = local_rt.as_ref() {
                        match rt.block_on(kokoro_micro::TtsEngine::new()) {
                            Ok(engine) => kokoro = Some(engine),
                            Err(err) => {
                                tracing::warn!("Speech voice unavailable, staying silent: {err}");
                                kokoro_failed = true;
                            }
                        }
                    }
                }
                let Some(engine) = kokoro.as_ref() else {
                    signals.set_speaking(false);
                    continue;
                };
                signals.set_speaking(true);
                match engine.synthesize_with_options(&text, Some(voice.as_str()), 1.0, 1.0, None) {
                    Ok(samples) if !samples.is_empty() && signals.may_speak(stops) => {
                        if output.is_none() {
                            output = open_output();
                        }
                        if let Some(o) = &output {
                            signals.set_playing(Some(Arc::clone(&o.sink)));
                            o.sink.append(SamplesBuffer::new(1, 24_000, samples));
                            o.sink.play();
                        }
                    }
                    Ok(_) => {}
                    Err(err) => tracing::warn!("Speech synthesis error: {err}"),
                }
                if output.as_ref().is_none_or(|o| o.sink.empty()) {
                    signals.set_speaking(false);
                }
            }
            TtsCommand::Stop => {
                output = None;
                signals.set_speaking(false);
            }
            TtsCommand::Shutdown => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The voice's own thread takes part in none of this, as when it prepares the next sentence.
    #[test]
    fn a_stop_silences_what_is_playing_at_once() {
        let worker = TtsWorker::spawn(false);
        let (sink, sound) = Sink::new_idle();
        let sink = Arc::new(sink);
        sink.append(SamplesBuffer::new(1, 24_000, vec![0.5_f32; 24_000]));
        worker.signals.set_playing(Some(Arc::clone(&sink)));
        worker.stop();
        let heard = sound.take(24_000).filter(|sample| *sample != 0.0).count();
        assert!(heard < 2_400, "{heard} of 24000 samples were still heard");
        worker.shutdown();
    }
}
