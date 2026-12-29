pub mod download;
pub mod stt;
pub mod tts;

use crate::roles::pick_for_voice;
use crate::db::{ChatRecord, MessageBlockRecord};
use crate::events::{AppEvent, EventBus};
use crate::provider::{ChatMessageInput, ChatStreamRequest, StreamBlock};
use crate::runner::{StartTurnRequest, answer_limit, estimate_tokens};
use crate::GlassCore;
use anyhow::{anyhow, Result};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Weak};
use std::time::Duration;
use stt::SttWorker;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::RwLock;
use tts::TtsWorker;
use uuid::Uuid;

/// Run key for Quick Q&A, which has no chat of its own.
pub const QUICK_QA_KEY: &str = "voice-quick-qa";

/// The error of a request that the user stopped. Not worth telling them about.
const STOPPED: &str = "Stopped";
const BUSY: &str = "Still working on the last request. Press Stop to cancel it.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceStatus {
    Standby,
    Listening,
    Transcribing,
    Thinking,
    Speaking,
    Muted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceInteraction {
    pub id: String,
    pub kind: String, // "announcement" | "status_brief" | "spawn_chat" | "quick_qa"
    pub transcript: Option<String>,
    pub reply: String,
    pub model_id: Option<String>,
    pub spawned_chat_id: Option<String>,
    pub open_in_split: bool,
    pub promotable: bool,
    /// The reply was invented by the mock engine
    pub mock: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceDirectorSnapshot {
    pub status: VoiceStatus,
    pub muted: bool,
    pub stt_model_present: bool,
    pub tts_model_present: bool,
    pub active_runs_watched: usize,
    pub last_announcement: Option<String>,
    pub interactions: Vec<VoiceInteraction>,
}

/// `turn` counts voice requests. A request may only change the status while its own turn is the
/// latest, so one that was stopped can't end or overwrite the next one.
struct VoiceState {
    status: VoiceStatus,
    turn: u64,
    /// The turn whose answer goes on being written, but not spoken
    hushed: Option<u64>,
}

const SPEAK_EVERY: Duration = Duration::from_secs(60);
/// How long an announcement waits before it looks again whether the user is done talking.
const HOLD: Duration = Duration::from_secs(2);

/// Agents' jobs that ended and weren't spoken about yet.
#[derive(Default)]
struct EndedJobs {
    finished: u32,
    failed: u32,
    last_spoken: Option<tokio::time::Instant>,
    held_until: Option<tokio::time::Instant>,
}

impl EndedJobs {
    fn add(&mut self, status: &str) {
        match status {
            "completed" => self.finished += 1,
            "failed" => self.failed += 1,
            // Whoever cancelled it knows
            _ => {}
        }
    }

    fn speak_at(&self) -> Option<tokio::time::Instant> {
        let now = tokio::time::Instant::now();
        let earliest = self.last_spoken.map(|at| at + SPEAK_EVERY).max(self.held_until);
        (self.finished + self.failed > 0).then(|| earliest.map_or(now, |at| now.max(at)))
    }

    /// The user is talking, or waits for an answer.
    fn hold(&mut self) {
        self.held_until = Some(tokio::time::Instant::now() + HOLD);
    }

    fn take_summary(&mut self) -> String {
        let (finished, failed) = (std::mem::take(&mut self.finished), std::mem::take(&mut self.failed));
        self.last_spoken = Some(tokio::time::Instant::now());
        let jobs = |n: u32| if n == 1 { "One local job".to_string() } else { format!("{n} local jobs") };
        match (finished, failed) {
            (n, 0) => format!("{} finished.", jobs(n)),
            (0, n) => format!("{} failed.", jobs(n)),
            (n, bad) => format!("{} finished, {bad} failed.", jobs(n)),
        }
    }
}

pub struct VoiceDirector {
    events: EventBus,
    stt: SttWorker,
    tts: TtsWorker,
    state: RwLock<VoiceState>,
    last_announcement: RwLock<Option<String>>,
    interactions: RwLock<VecDeque<VoiceInteraction>>,
}

impl VoiceDirector {
    pub fn new(events: EventBus, audio_enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            events,
            stt: SttWorker::spawn(),
            tts: TtsWorker::spawn(audio_enabled),
            state: RwLock::new(VoiceState {
                status: VoiceStatus::Standby,
                turn: 0,
                hushed: None,
            }),
            last_announcement: RwLock::new(None),
            interactions: RwLock::new(VecDeque::with_capacity(24)),
        })
    }

    /// Applies the saved mute setting at launch, before the UI connects.
    pub fn restore_muted(&self) {
        self.tts.set_muted(true);
    }

    /// Re-sends the current state, e.g. after a speech-to-text model was installed.
    pub async fn refresh(&self, core: &GlassCore) {
        self.publish_snapshot(core).await;
    }

    /// Push-to-talk toggle for the system-wide shortcut: first press listens, second one answers.
    pub async fn toggle_listening(&self, core: Arc<GlassCore>) {
        let outcome = if self.state.read().await.status == VoiceStatus::Listening {
            self.stop_listening_and_handle(Arc::clone(&core)).await.map(|_| ())
        } else {
            self.start_listening(&core).await.map(|_| ())
        };
        self.report(outcome);
    }

    /// Tells the user about a failure that no screen is waiting for.
    fn report(&self, outcome: Result<()>) {
        if let Err(err) = outcome {
            let message = err.to_string();
            if message != STOPPED {
                self.events
                    .publish(AppEvent::notice(format!("Voice: {message}")));
            }
        }
    }

    /// Changes the status if `turn` is still the latest request.
    async fn advance(&self, turn: u64, status: VoiceStatus) -> bool {
        let mut state = self.state.write().await;
        let current = state.turn == turn;
        if current {
            state.status = status;
        }
        current
    }

    async fn check_current(&self, turn: u64) -> Result<()> {
        if self.state.read().await.turn == turn {
            Ok(())
        } else {
            Err(anyhow!(STOPPED))
        }
    }

    /// Ends a turn that failed and passes the error on.
    async fn fail<T>(&self, core: &GlassCore, turn: u64, err: anyhow::Error) -> Result<T> {
        if self.advance(turn, VoiceStatus::Standby).await {
            self.publish_snapshot(core).await;
        }
        Err(err)
    }

    /// Keeps the list of agents' jobs in the voice panel. When the user turned that on, it also
    /// says aloud that jobs ended, at most once a minute however many there were.
    pub fn spawn_cockpit_observer(self: &Arc<Self>, core: Weak<GlassCore>) {
        let director = Arc::clone(self);
        let mut rx = self.events.subscribe();
        let mut speaking = self.tts.watch_speaking();

        tokio::spawn(async move {
            enum Next {
                Event(Result<AppEvent, RecvError>),
                Announce,
                Speech,
            }
            let mut ended = EndedJobs::default();
            loop {
                let due = ended.speak_at();
                let next = tokio::select! {
                    evt = rx.recv() => Next::Event(evt),
                    Ok(()) = speaking.changed() => Next::Speech,
                    _ = tokio::time::sleep_until(due.unwrap_or_else(tokio::time::Instant::now)), if due.is_some() => Next::Announce,
                };
                let Some(core) = core.upgrade() else { break };
                let received = match next {
                    Next::Event(received) => Some(received),
                    Next::Announce => None,
                    Next::Speech => {
                        director.publish_snapshot(&core).await;
                        continue;
                    }
                };
                let Some(received) = received else {
                    if director.state.read().await.status != VoiceStatus::Standby {
                        ended.hold();
                        continue;
                    }
                    let summary = ended.take_summary();
                    if core.config.read().await.voice_announce_orchestrator
                        && !director.tts.is_muted()
                    {
                        director.tts.speak(summary, false);
                    }
                    continue;
                };
                match received {
                    Ok(AppEvent::OrchestratorRequestReceived {
                        sender_label, model_id, title, ..
                    }) => {
                        let model = pretty_model(&model_id);
                        director
                            .log_announcement(
                                &core,
                                format!("Incoming task from {sender_label} routed to {model}: {title}."),
                            )
                            .await;
                    }
                    Ok(AppEvent::OrchestratorRequestCompleted {
                        sender_label, duration_ms, status, ..
                    }) => {
                        let text = match status.as_str() {
                            "completed" => format!(
                                "Local output finished in {:.1} seconds. Sending back to {sender_label}.",
                                (duration_ms as f64 / 1000.0).max(0.1)
                            ),
                            "cancelled" => format!("The task from {sender_label} was cancelled."),
                            _ => format!("The task from {sender_label} failed."),
                        };
                        if core.config.read().await.voice_announce_orchestrator {
                            ended.add(&status);
                        }
                        director.log_announcement(&core, text).await;
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!("Voice Director observer lagged by {skipped} events; continuing");
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    async fn log_announcement(&self, core: &GlassCore, text: String) {
        *self.last_announcement.write().await = Some(text.clone());
        self.push_interaction(VoiceInteraction {
            id: Uuid::new_v4().to_string(),
            kind: "announcement".to_string(),
            transcript: None,
            reply: text,
            model_id: None,
            spawned_chat_id: None,
            open_in_split: false,
            promotable: false,
            mock: false,
            created_at: Utc::now().to_rfc3339(),
        })
        .await;
        self.publish_snapshot(core).await;
    }

    async fn push_interaction(&self, item: VoiceInteraction) {
        let mut guard = self.interactions.write().await;
        if guard.len() >= 20 {
            guard.pop_back();
        }
        guard.push_front(item);
    }

    pub async fn snapshot(&self, core: &GlassCore) -> VoiceDirectorSnapshot {
        let muted = self.tts.is_muted();
        let raw_status = self.state.read().await.status;
        let status = match raw_status {
            VoiceStatus::Standby if self.tts.is_speaking() => VoiceStatus::Speaking,
            VoiceStatus::Standby if muted => VoiceStatus::Muted,
            other => other,
        };
        let stt_model = core.config.read().await.current_profile().voice_stt_model;
        let stt_model_present = SttWorker::resolve_whisper_model(&stt_model).is_some();
        let active_runs_watched = core.get_active_runs().await.len();

        VoiceDirectorSnapshot {
            status,
            muted,
            stt_model_present,
            tts_model_present: tts::voice_model_present(),
            active_runs_watched,
            last_announcement: self.last_announcement.read().await.clone(),
            interactions: self.interactions.read().await.iter().cloned().collect(),
        }
    }

    async fn publish_snapshot(&self, core: &GlassCore) {
        let snap = self.snapshot(core).await;
        self.events.publish(AppEvent::VoiceStateUpdated(snap));
    }

    pub async fn set_muted(&self, core: &GlassCore, muted: bool) -> VoiceDirectorSnapshot {
        self.tts.set_muted(muted);
        let _ = core
            .db
            .set_ui_state("voiceMuted", &serde_json::json!(muted))
            .await;
        let snap = self.snapshot(core).await;
        self.events.publish(AppEvent::VoiceStateUpdated(snap.clone()));
        snap
    }

    pub fn evict_stt_cache(&self) {
        self.stt.evict_cache();
    }

    /// Stops listening, speech and any Quick Q&A answer still being generated. An answer that is
    /// read out while the model still writes it is only silenced: it appears when it is done, and
    /// a second stop ends it.
    pub async fn stop_speaking(&self, core: &GlassCore) -> VoiceDirectorSnapshot {
        let only_hush = {
            let mut state = self.state.write().await;
            let only_hush = state.status == VoiceStatus::Thinking && self.tts.is_speaking();
            if only_hush {
                state.hushed = Some(state.turn);
            } else {
                state.turn += 1;
                state.status = VoiceStatus::Standby;
            }
            // Still holding the state, so that no sentence slips in between
            self.tts.stop();
            only_hush
        };
        if !only_hush {
            self.stt.cancel_capture();
            core.cancel_run(QUICK_QA_KEY).await;
        }
        let snap = self.snapshot(core).await;
        self.events.publish(AppEvent::VoiceStateUpdated(snap.clone()));
        snap
    }

    pub async fn start_listening(&self, core: &Arc<GlassCore>) -> Result<VoiceDirectorSnapshot> {
        // Checked first: otherwise the user finds out only after speaking
        let stt_model = core.config.read().await.current_profile().voice_stt_model;
        if SttWorker::resolve_whisper_model(&stt_model).is_none() {
            return Err(anyhow!(
                "Speech input needs a model first. Download it in Settings > Voice, or type your request."
            ));
        }
        let turn = {
            let mut state = self.state.write().await;
            match state.status {
                VoiceStatus::Listening | VoiceStatus::Transcribing | VoiceStatus::Thinking => {
                    return Err(anyhow!(BUSY));
                }
                _ => {}
            }
            state.turn += 1;
            state.status = VoiceStatus::Listening;
            state.turn
        };
        self.tts.stop();
        if let Err(err) = self.stt.start_capture().await {
            return self.fail(core, turn, anyhow!(err)).await;
        }
        if self.check_current(turn).await.is_err() {
            // Stopped while the microphone was still opening
            self.stt.cancel_capture();
        }

        let weak = Arc::downgrade(core);
        tokio::spawn(async move {
            tokio::time::sleep(stt::MAX_CAPTURE).await;
            let Some(core) = weak.upgrade() else { return };
            let still_listening = {
                let state = core.voice.state.read().await;
                state.turn == turn && state.status == VoiceStatus::Listening
            };
            if still_listening {
                let outcome = core
                    .voice
                    .stop_listening_and_handle(Arc::clone(&core))
                    .await;
                core.voice.report(outcome.map(|_| ()));
            }
        });

        let snap = self.snapshot(core).await;
        self.events.publish(AppEvent::VoiceStateUpdated(snap.clone()));
        Ok(snap)
    }

    pub async fn stop_listening_and_handle(
        &self,
        core: Arc<GlassCore>,
    ) -> Result<VoiceInteraction> {
        let turn = {
            let mut state = self.state.write().await;
            if state.status != VoiceStatus::Listening {
                return Err(anyhow!(STOPPED));
            }
            state.status = VoiceStatus::Transcribing;
            state.turn
        };
        self.publish_snapshot(&core).await;

        let stt_model = core.config.read().await.current_profile().voice_stt_model;
        let heard = match self.stt.stop_and_transcribe(stt_model).await {
            Ok(t) if t.trim().is_empty() => Err(anyhow!("No speech was recognized")),
            Ok(t) => Ok(t),
            Err(err) => Err(anyhow!(err)),
        };
        match heard {
            Ok(transcript) => {
                if !self.advance(turn, VoiceStatus::Thinking).await {
                    return Err(anyhow!(STOPPED));
                }
                self.run_directive(core, transcript.trim().to_string(), turn)
                    .await
            }
            Err(err) => self.fail(&core, turn, err).await,
        }
    }

    /// Handles a typed request: a question about what is running, a new chat, or a quick question.
    pub async fn handle_directive(
        &self,
        core: Arc<GlassCore>,
        transcript: String,
    ) -> Result<VoiceInteraction> {
        let cleaned = transcript.trim().to_string();
        if cleaned.is_empty() {
            return Err(anyhow!("Empty directive"));
        }
        let turn = {
            let mut state = self.state.write().await;
            match state.status {
                VoiceStatus::Transcribing | VoiceStatus::Thinking => return Err(anyhow!(BUSY)),
                // Typing instead of speaking after all
                VoiceStatus::Listening => self.stt.cancel_capture(),
                _ => {}
            }
            state.turn += 1;
            state.status = VoiceStatus::Thinking;
            state.turn
        };
        self.run_directive(core, cleaned, turn).await
    }

    /// Call with the status already set to `Thinking` for `turn`.
    async fn run_directive(
        &self,
        core: Arc<GlassCore>,
        text: String,
        turn: u64,
    ) -> Result<VoiceInteraction> {
        self.publish_snapshot(&core).await;
        let lower = text.to_lowercase();
        let result = if is_status_query(&lower) {
            Ok(self.answer_live_status(&core, text).await)
        } else if is_spawn_command(&lower) {
            self.spawn_chat_from_voice(&core, text, turn).await
        } else {
            self.answer_quick_research(&core, text, turn).await
        };
        let interaction = match result {
            Ok(i) => i,
            Err(err) => return self.fail(&core, turn, err).await,
        };

        self.push_interaction(interaction.clone()).await;
        self.advance(turn, VoiceStatus::Standby).await;
        // A quick answer was spoken while it was written
        if interaction.kind != "quick_qa" {
            self.speak_on(&mut Speech::default(), &interaction.reply, true, turn).await;
        }
        self.publish_snapshot(&core).await;
        Ok(interaction)
    }

    async fn answer_live_status(&self, core: &GlassCore, transcript: String) -> VoiceInteraction {
        let active = core.get_active_runs().await;
        let models = core.list_models().await.unwrap_or_default();
        let loaded_names: Vec<String> = models
            .iter()
            .filter(|m| m.state == crate::provider::ModelState::Loaded)
            .map(|m| m.display_name.clone())
            .collect();

        let reply = if active.is_empty() {
            if loaded_names.is_empty() {
                "All local runs are idle and no models are currently loaded in unified memory."
                    .to_string()
            } else {
                format!(
                    "No streams are actively running right now. {} {} loaded and ready.",
                    loaded_names.join(", "),
                    if loaded_names.len() == 1 { "is" } else { "are" }
                )
            }
        } else {
            let summaries: Vec<String> = active
                .iter()
                .map(|r| {
                    let who = pretty_caller(&r.origin);
                    let secs = (r.elapsed_ms as f64 / 1000.0).max(0.1);
                    let tool_note = r
                        .current_tool
                        .as_ref()
                        .map(|t| format!(" running `{t}`"))
                        .unwrap_or_default();
                    format!(
                        "{who} on {} ({}{tool_note}, {secs:.1}s, {} tok): \"{}\"",
                        pretty_model(&r.model_id),
                        r.phase.replace('_', " "),
                        r.output_tokens,
                        r.title
                    )
                })
                .collect();
            format!(
                "{} active {} running: {}.",
                active.len(),
                if active.len() == 1 { "stream is" } else { "streams are" },
                summaries.join("; ")
            )
        };

        VoiceInteraction {
            id: Uuid::new_v4().to_string(),
            kind: "status_brief".to_string(),
            transcript: Some(transcript),
            reply,
            model_id: None,
            spawned_chat_id: None,
            open_in_split: false,
            promotable: false,
            mock: false,
            created_at: Utc::now().to_rfc3339(),
        }
    }

    async fn spawn_chat_from_voice(
        &self,
        core: &Arc<GlassCore>,
        transcript: String,
        turn: u64,
    ) -> Result<VoiceInteraction> {
        let models = core.list_models_waking().await?;
        self.check_current(turn).await?;
        let active_before = core.get_active_runs().await.len();
        let ready_model = pick_for_voice(&*core.config.read().await, &models);
        let chosen_model = match_requested_model(&transcript, &models)
            .or_else(|| ready_model.map(|m| m.id.clone()))
            .or_else(|| models.first().map(|m| m.id.clone()))
            .ok_or_else(|| {
                anyhow!("No local models available yet. Start LM Studio or pull a model in Model Shop.")
            })?;

        let folder = if transcript.to_lowercase().contains("coding")
            || transcript.to_lowercase().contains("test")
            || transcript.to_lowercase().contains("refactor")
        {
            Some("coding".to_string())
        } else if transcript.to_lowercase().contains("writing")
            || transcript.to_lowercase().contains("draft")
        {
            Some("writing".to_string())
        } else {
            None
        };

        let (started, _done_rx) = core
            .start_chat_turn(StartTurnRequest {
                chat_id: None,
                title: None,
                origin: "voice".to_string(),
                sender_label: Some("Voice Director".to_string()),
                model_id: chosen_model.clone(),
                prompt: transcript.clone(),
                context: Some("Spawned autonomously by Voice Director".to_string()),
                folder_id: folder,
                tools_enabled: true,
                ..Default::default()
            })
            .await?;

        let open_in_split = active_before >= 1;
        self.events.publish(AppEvent::VoiceChatSpawned {
            chat_id: started.chat.id.clone(),
            open_in_split,
        });

        let reply = if open_in_split {
            format!(
                "Started a new chat with {} and opened Split-View alongside your active run.",
                pretty_model(&chosen_model)
            )
        } else {
            format!(
                "Started a new local chat with {}.",
                pretty_model(&chosen_model)
            )
        };

        Ok(VoiceInteraction {
            id: Uuid::new_v4().to_string(),
            kind: "spawn_chat".to_string(),
            transcript: Some(transcript),
            reply,
            model_id: Some(chosen_model),
            spawned_chat_id: Some(started.chat.id),
            open_in_split,
            promotable: false,
            mock: false,
            created_at: Utc::now().to_rfc3339(),
        })
    }

    async fn answer_quick_research(
        &self,
        core: &Arc<GlassCore>,
        transcript: String,
        turn: u64,
    ) -> Result<VoiceInteraction> {
        let models = core.list_models_waking().await?;
        self.check_current(turn).await?;
        let fast_model = pick_for_voice(&*core.config.read().await, &models)
            .or_else(|| {
                models.iter().min_by(|a, b| {
                    a.size_gb
                        .partial_cmp(&b.size_gb)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            })
            .map(|m| m.id.clone())
            .ok_or_else(|| {
                anyhow!("No local models available for Voice Quick Q&A.")
            })?;

        let (run, mut stop_rx) = core
            .runner
            .begin_aux_run(QUICK_QA_KEY, &transcript, "voice", &fast_model)
            .await?;
        let answer = tokio::select! {
            biased;
            _ = &mut stop_rx => Err(anyhow!(STOPPED)),
            res = self.stream_quick_answer(core, &fast_model, &transcript, turn) => res,
        };
        core.runner.end_aux_run(run).await;
        let answer = answer?;

        Ok(VoiceInteraction {
            id: Uuid::new_v4().to_string(),
            kind: "quick_qa".to_string(),
            transcript: Some(transcript),
            reply: answer,
            model_id: Some(fast_model),
            spawned_chat_id: None,
            open_in_split: false,
            promotable: true,
            mock: core.active_provider().await.is_mock(),
            created_at: Utc::now().to_rfc3339(),
        })
    }

    async fn stream_quick_answer(
        &self,
        core: &Arc<GlassCore>,
        fast_model: &str,
        transcript: &str,
        turn: u64,
    ) -> Result<String> {
        let context = core.ensure_model_ready_for_inference(fast_model).await?;

        let provider = core.active_provider().await;
        // Prefer Reasoning::Off (or Low) for snappy spoken Q&A instead of 20s chains of thought.
        let quick_reasoning = core
            .list_models()
            .await
            .ok()
            .and_then(|models| models.into_iter().find(|m| m.id == fast_model))
            .and_then(|m| {
                if m.offers(crate::provider::Reasoning::Off) {
                    Some(crate::provider::Reasoning::Off)
                } else if m.offers(crate::provider::Reasoning::Low) {
                    Some(crate::provider::Reasoning::Low)
                } else {
                    None
                }
            });
        let mut rx = provider
            .stream_chat(ChatStreamRequest {
                chat_id: QUICK_QA_KEY.to_string(),
                model_id: fast_model.to_string(),
                messages: vec![ChatMessageInput {
                    role: "user".to_string(),
                    content: transcript.to_string(),
                }],
                max_tokens: Some(answer_limit(estimate_tokens(transcript), context)),
                reasoning: quick_reasoning,
                origin: "voice".to_string(),
                ..Default::default()
            })
            .await?;

        let mut answer = String::new();
        let mut thought = String::new();
        let mut speech = Speech::default();
        while let Some(block) = rx.recv().await {
            match block {
                StreamBlock::ThoughtDelta(delta) => thought.push_str(&delta),
                StreamBlock::ReasoningWasAnswer => answer = std::mem::take(&mut thought),
                StreamBlock::TextDelta(delta) => {
                    answer.push_str(&delta);
                    self.speak_on(&mut speech, &answer, false, turn).await;
                }
                StreamBlock::Error(msg) => return Err(anyhow!(msg)),
                _ => {}
            }
        }
        if answer.trim().is_empty() {
            answer = "The local model returned no text for that question.".to_string();
        }
        self.speak_on(&mut speech, &answer, true, turn).await;
        Ok(answer)
    }

    /// Says what has come to a text's first sentences since the last time, unless the user has
    /// stopped this turn. Holding the state keeps a stop from slipping in between.
    async fn speak_on(&self, speech: &mut Speech, text: &str, is_whole: bool, turn: u64) {
        let first = speech.said == 0;
        let Some(next) = speech.next(text, is_whole) else { return };
        let state = self.state.read().await;
        if state.turn == turn && state.hushed != Some(turn) {
            self.tts.speak(next, first);
        }
    }

    /// Promotes an ephemeral Quick Research Q&A card into a persisted SQLite chat thread.
    pub async fn promote_qa_to_chat(
        &self,
        core: &GlassCore,
        interaction_id: &str,
    ) -> Result<ChatRecord> {
        let found = self
            .interactions
            .read()
            .await
            .iter()
            .find(|i| i.id == interaction_id)
            .cloned()
            .ok_or_else(|| anyhow!("Voice interaction not found: {interaction_id}"))?;

        let prompt = found
            .transcript
            .clone()
            .unwrap_or_else(|| "Voice Director Research".to_string());
        let model_id = found
            .model_id
            .clone()
            .ok_or_else(|| anyhow!("That answer has no model recorded, so it can't become a chat"))?;

        let chat_id = Uuid::new_v4().to_string();
        let title = if prompt.chars().count() <= 46 {
            prompt.clone()
        } else {
            let mut s: String = prompt.chars().take(45).collect();
            s.push('…');
            s
        };

        let chat = core
            .db
            .create_chat(
                &chat_id,
                &title,
                "voice",
                Some("Voice Director"),
                Some("research"),
                &model_id,
                "completed",
            )
            .await?;

        let u_id = Uuid::new_v4().to_string();
        core.db.insert_message(&u_id, &chat.id, "user").await?;
        core.db
            .upsert_block(&MessageBlockRecord {
                id: Uuid::new_v4().to_string(),
                message_id: u_id,
                seq_index: 0,
                block_type: "text".to_string(),
                content: prompt,
                metadata_json: json!({ "origin": "voice", "promoted": true }).to_string(),
            })
            .await?;

        let a_id = Uuid::new_v4().to_string();
        core.db.insert_answer(&a_id, &chat.id, &model_id).await?;
        core.db.set_outcome(&a_id, "completed").await?;
        core.db
            .upsert_block(&MessageBlockRecord {
                id: Uuid::new_v4().to_string(),
                message_id: a_id,
                seq_index: 0,
                block_type: "text".to_string(),
                content: found.reply.clone(),
                metadata_json: json!({ "promoted_from_voice": true, "mock": found.mock }).to_string(),
            })
            .await?;

        // Mark interaction promoted
        if let Some(item) = self
            .interactions
            .write()
            .await
            .iter_mut()
            .find(|i| i.id == interaction_id)
        {
            item.promotable = false;
            item.spawned_chat_id = Some(chat.id.clone());
        }

        self.events.publish(AppEvent::ChatUpdated(chat.clone()));
        self.publish_snapshot(core).await;
        Ok(chat)
    }

    pub async fn shutdown_async(&self) {
        self.stt.signal_shutdown();
        self.tts.signal_shutdown();
        let stt_h = self.stt.take_handle();
        let tts_h = self.tts.take_handle();
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            tokio::task::spawn_blocking(move || {
                if let Some(h) = stt_h {
                    let _ = h.join();
                }
                if let Some(h) = tts_h {
                    let _ = h.join();
                }
            }),
        )
        .await;
    }

    pub fn shutdown(&self) {
        self.stt.shutdown();
        self.tts.shutdown();
    }
}

fn is_status_query(lower: &str) -> bool {
    let status_of_cockpit = lower.contains("status of ")
        && [
            "run", "runs", "job", "jobs", "model", "models", "cockpit", "neon", "claude",
            "codex", "cursor", "agent", "agents", "chat", "task", "refactor", "glassroom",
        ]
        .iter()
        .any(|kw| lower.contains(kw));
    lower.contains("what's running")
        || lower.contains("whats running")
        || lower.contains("what is running")
        || lower.contains("active runs")
        || lower.contains("which models are loaded")
        || status_of_cockpit
        || lower.contains("cockpit status")
        || lower.contains("run status")
        || lower.contains("my progress")
        || lower.contains("refactor going")
        || lower.contains("task going")
        || lower.contains("how's neon")
        || lower.contains("how is neon")
        || lower.contains("how's claude")
        || lower.contains("how is claude")
        || lower.trim() == "status"
}

fn is_spawn_command(lower: &str) -> bool {
    let mentions_chat_target = lower.contains("chat")
        || lower.contains("thread")
        || lower.contains("session")
        || lower.contains("split")
        || lower.contains("qwen")
        || lower.contains("gemma")
        || lower.contains("mistral")
        || lower.contains("llama")
        || lower.contains("deepseek")
        || lower.contains("muse");
    let explicit_verb = lower.starts_with("start ")
        || lower.starts_with("open ")
        || lower.starts_with("launch ")
        || lower.starts_with("spin up")
        || lower.starts_with("create a ");
    (explicit_verb && mentions_chat_target)
        || lower.contains("new chat")
        || lower.contains("coding chat")
        || lower.contains("research chat")
}

fn match_requested_model(
    transcript: &str,
    models: &[crate::provider::ModelInfo],
) -> Option<String> {
    let lower = transcript.to_lowercase();
    for m in models {
        let id_l = m.id.to_lowercase();
        let name_l = m.display_name.to_lowercase();
        if lower.contains(&id_l) || lower.contains(&name_l) {
            return Some(m.id.clone());
        }
        if lower.contains("qwen4") && id_l.contains("qwen4") {
            return Some(m.id.clone());
        }
        if lower.contains("qwen3") && id_l.contains("qwen3") {
            return Some(m.id.clone());
        }
        if lower.contains("coder") && id_l.contains("coder") {
            return Some(m.id.clone());
        }
        if lower.contains("mistral") && id_l.contains("mistral") {
            return Some(m.id.clone());
        }
        if lower.contains("gemma") && id_l.contains("gemma") {
            return Some(m.id.clone());
        }
    }
    None
}

fn pretty_caller(origin: &str) -> &str {
    match origin {
        "neon" => "Neon",
        "claude" => "Claude",
        "voice" => "Voice",
        "agent" => "Another agent",
        _ => "Manual chat",
    }
}

fn pretty_model(model_id: &str) -> String {
    model_id
        .replace("-mlx", "")
        .replace("-4bit", "")
        .replace("-fp8", "")
        .replace('-', " ")
}

/// About so much of an answer is spoken, up to the end of a sentence. The rest is on the screen.
const SPOKEN_CHARS: usize = 280;

static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").expect("a fixed pattern"));
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S*[\w/]").expect("a fixed pattern"));
static LINE_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:#{1,6}\s+|>\s*|[-*•+]\s+|\d{1,3}[.)](?:\s+|$))+").expect("a fixed pattern"));

/// Short forms that are usually followed by the rest of the sentence.
const SHORT_FORMS: [&str; 14] =
    ["dr", "mr", "mrs", "ms", "prof", "st", "vs", "approx", "incl", "nr", "ca", "bzw", "evtl", "inkl"];

/// How far the beginning of an answer has been spoken while it is still being written.
#[derive(Default)]
struct Speech {
    /// Sentences, and their characters
    said: usize,
    chars: usize,
    is_over: bool,
}

impl Speech {
    /// The sentences of `text` that are finished and weren't there the last time.
    fn next(&mut self, text: &str, is_whole: bool) -> Option<String> {
        if self.is_over {
            return None;
        }
        let ready = if is_whole { text } else { &text[..finished(text)] };
        let mut new: Vec<String> = Vec::new();
        for sentence in sentences(ready).into_iter().skip(self.said) {
            let length = sentence.chars().count();
            if self.said > 0 && self.chars + length > SPOKEN_CHARS {
                self.is_over = true;
                break;
            }
            self.said += 1;
            self.chars += length;
            new.push(sentence);
        }
        if is_whole {
            self.is_over = true;
            if self.said == 0 && !text.trim().is_empty() {
                return Some("The answer is on the screen.".to_string());
            }
        }
        (!new.is_empty()).then(|| new.join(" "))
    }
}

/// Whether a sentence ends with `c`, which stands after `before`. "3.5", "main.rs" and "e.g." have
/// no end inside.
fn sentence_end(before: &str, c: char, next: Option<char>) -> bool {
    matches!(c, '。' | '！' | '？')
        || (matches!(c, '.' | '!' | '?')
            && next.is_some_and(char::is_whitespace)
            && !(c == '.' && is_short_form(before)))
}

/// Whether the point after `before` belongs to a short form: "e.g", "z.B", "J" or "Dr".
fn is_short_form(before: &str) -> bool {
    let word = before.rsplit(|c: char| !c.is_alphanumeric() && c != '.').next().unwrap_or_default();
    let one_letter = |part: &str| part.chars().count() == 1 && part.contains(char::is_alphabetic);
    (word.split('.').all(one_letter) && word != "I")
        || SHORT_FORMS.contains(&word.to_lowercase().as_str())
}

/// The length of the part of a growing text that ends with a sentence or a line.
fn finished(text: &str) -> usize {
    let mut signs = text.char_indices().rev();
    let mut next = None;
    signs
        .find_map(|(at, c)| {
            let ends = c == '\n' || sentence_end(&text[..at], c, next);
            next = Some(c);
            ends.then_some(at + c.len_utf8())
        })
        .unwrap_or(0)
}

/// The sentences of an answer the way a person would read them out: no code, no tables, and the
/// words of a link instead of its address.
fn sentences(text: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut is_code = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            is_code = !is_code;
            continue;
        }
        if is_code || line.starts_with('|') {
            continue;
        }
        let line = LINE_START.replace(line, "");
        let line = LINK.replace_all(&line, "$1");
        let line = ADDRESS.replace_all(&line, "a web address").replace("**", "").replace('`', "");
        let mut from = 0;
        let mut signs = line.char_indices().peekable();
        while let Some((at, c)) = signs.next() {
            let next = signs.peek().map(|(_, c)| *c);
            if next.is_none() || sentence_end(&line[..at], c, next) {
                let sentence = line[from..at + c.len_utf8()].trim();
                from = at + c.len_utf8();
                if sentence.contains(char::is_alphanumeric) {
                    all.push(whole_words(sentence));
                }
            }
        }
    }
    all
}

/// A sentence without an end, as models sometimes write, stops after a word.
fn whole_words(sentence: &str) -> String {
    let Some((limit, _)) = sentence.char_indices().nth(2 * SPOKEN_CHARS) else {
        return sentence.to_string();
    };
    let end = sentence[..limit].rfind(char::is_whitespace).unwrap_or(limit);
    sentence[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn many_jobs_are_spoken_about_once_a_minute() {
        let mut ended = EndedJobs::default();
        assert!(ended.speak_at().is_none());
        ended.add("cancelled");
        assert!(ended.speak_at().is_none());
        ended.add("completed");
        let start = tokio::time::Instant::now();
        assert_eq!(ended.speak_at(), Some(start), "the first one is spoken at once");
        assert_eq!(ended.take_summary(), "One local job finished.");

        for status in ["completed", "failed", "completed", "completed"] {
            tokio::time::sleep(Duration::from_secs(5)).await;
            ended.add(status);
        }
        assert_eq!(ended.speak_at(), Some(start + SPEAK_EVERY));
        assert_eq!(ended.take_summary(), "3 local jobs finished, 1 failed.");
        assert!(ended.speak_at().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn an_announcement_waits_while_the_user_talks() {
        let mut ended = EndedJobs::default();
        ended.add("completed");
        ended.hold();
        let now = tokio::time::Instant::now();
        assert_eq!(ended.speak_at(), Some(now + HOLD));
        tokio::time::sleep(HOLD).await;
        assert_eq!(ended.speak_at(), Some(now + HOLD));
        assert_eq!(ended.take_summary(), "One local job finished.");
    }

    /// Feeds an answer in small pieces, as a model writes it.
    fn spoken(answer: &str) -> Vec<String> {
        let (mut speech, mut so_far, mut said) = (Speech::default(), String::new(), Vec::new());
        for c in answer.chars() {
            so_far.push(c);
            said.extend(speech.next(&so_far, false));
        }
        said.extend(speech.next(&so_far, true));
        said
    }

    #[test]
    fn sentences_are_spoken_as_they_are_finished() {
        assert_eq!(
            spoken("## Short\n\nVersion 3.5 is **out**. See [the notes](https://a.b/c) in `main.rs`! It is"),
            ["Short", "Version 3.5 is out.", "See the notes in main.rs!", "It is"]
        );
        assert_eq!(
            spoken("Run this:\n```sh\nrm -r x. y\n```\n| a | b. c |\n1. Then look at https://a.b/c.\n"),
            ["Run this:", "Then look at a web address."]
        );
        assert_eq!(spoken("```\ncode\n```\n| a |"), ["The answer is on the screen."]);
        assert_eq!(spoken("完成了。现在可以用"), ["完成了。", "现在可以用"]);
        assert_eq!(spoken(" "), Vec::<String>::new());
        assert_eq!(
            spoken("Use a fast one, e.g. Qwen. Dr. Smith (vs. J. Doe) agrees. So do I. Das gilt z. B. hier. Ja."),
            ["Use a fast one, e.g. Qwen.", "Dr. Smith (vs. J. Doe) agrees.", "So do I.", "Das gilt z. B. hier.", "Ja."]
        );
    }

    #[test]
    fn speech_ends_with_a_sentence() {
        let sentence = "This sentence has just about fifty characters in it.";
        let said = spoken(&[sentence; 20].join(" "));
        assert_eq!(said, [sentence; 5]);
        // The same in one piece
        let whole = Speech::default().next(&[sentence; 20].join(" "), true).unwrap();
        assert_eq!(whole, said.join(" "));
        let endless = spoken(&"word ".repeat(1000));
        assert!(endless.len() == 1 && endless[0].ends_with("word") && endless[0].len() < 600);
    }

    /// Speech starts while the model still writes. The user has heard enough, but wants to read it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_first_stop_only_silences_an_answer() {
        let dir = std::env::temp_dir().join(format!("glassroom_voice_{}", Uuid::new_v4()));
        let core = GlassCore::with_paths(crate::config::AppConfig::default(), &dir.join("g.db"))
            .await
            .unwrap();
        for stops in [1, 2] {
            let question = "Why is the sky blue?".to_string();
            let (voice, engine) = (Arc::clone(&core.voice), Arc::clone(&core));
            let asked = tokio::spawn(async move { voice.handle_directive(engine, question).await });
            for _ in 0..200 {
                if core.get_active_runs().await.iter().any(|r| r.job_id == QUICK_QA_KEY || r.origin == "voice") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            core.voice.tts.pretend_speaking();
            assert_eq!(core.voice.stop_speaking(&core).await.status, VoiceStatus::Thinking);
            let said = core.voice.tts.asked();
            if stops == 2 {
                assert_eq!(core.voice.stop_speaking(&core).await.status, VoiceStatus::Standby);
            }
            let answer = asked.await.unwrap();
            assert_eq!(answer.is_ok(), stops == 1, "after {stops}: {answer:?}");
            assert_eq!(core.voice.tts.asked(), said, "it went on talking");
            let kept = core.voice.snapshot(&core).await.interactions;
            assert_eq!(kept.iter().filter(|i| i.kind == "quick_qa").count(), 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn talking_shows_and_can_be_stopped() {
        let dir = std::env::temp_dir().join(format!("glassroom_voice_{}", Uuid::new_v4()));
        let core = GlassCore::with_paths(crate::config::AppConfig::default(), &dir.join("g.db"))
            .await
            .unwrap();
        core.voice.tts.pretend_speaking();
        assert_eq!(core.voice.snapshot(&core).await.status, VoiceStatus::Speaking);
        assert_eq!(core.voice.stop_speaking(&core).await.status, VoiceStatus::Standby);
        // Asked for before the stop, ready only after it
        let before = 0;
        assert!(!core.voice.tts.may_speak(before));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
