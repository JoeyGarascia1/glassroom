use crate::config::{AppConfig, ProviderMode};
use crate::db::ChatRecord;
use crate::provider::{ModelInfo, StreamBlock};
use crate::telemetry::{HourlyActivityPoint, MemorySnapshot};
use crate::voice::VoiceDirectorSnapshot;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineHealth {
    MockMode,
    Healthy,
    WakingEngine,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Downloading,
    Paused,
    Completed,
    Failed,
}

/// What the window shows of a dropped file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedFile {
    pub id: String,
    pub path: String,
    pub tokens: u32,
    /// What the model can't see of it. Of files that are dropped, `problems` says it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum AppEvent {
    ModelsUpdated(Vec<ModelInfo>),
    ModelLoadProgress {
        model_id: String,
        pct: f32,
        state: String,
    },
    MemoryUpdated(MemorySnapshot),
    /// All settings as they are now, whoever changed one.
    SettingsChanged(AppConfig),
    ActivityUpdated(Vec<HourlyActivityPoint>),
    EngineHealthChanged {
        health: EngineHealth,
        provider_mode: ProviderMode,
        detail: String,
    },
    ChatUpdated(ChatRecord),
    ChatDeleted {
        chat_id: String,
    },
    StreamBlockReceived {
        chat_id: String,
        message_id: String,
        block: StreamBlock,
    },
    /// An answer took the place of an earlier turn, which is gone now.
    MessagesRemoved {
        chat_id: String,
        message_ids: Vec<String>,
    },
    /// The user dropped files on the window. Their text stays in the backend.
    FilesDropped {
        files: Vec<DroppedFile>,
        /// Why others were not taken
        problems: Vec<String>,
        /// Where, from 0 to 1 across and down the window. A split view has two places to type
        at: Option<(f64, f64)>,
    },
    OrchestratorRequestReceived {
        chat_id: String,
        caller: String,
        sender_label: String,
        model_id: String,
        title: String,
    },
    OrchestratorRequestCompleted {
        chat_id: String,
        caller: String,
        sender_label: String,
        model_id: String,
        duration_ms: u64,
        status: String,
    },
    VoiceStateUpdated(VoiceDirectorSnapshot),
    VoiceChatSpawned {
        chat_id: String,
        open_in_split: bool,
    },
    /// Progress of a model or speech-to-text download, keyed by the shop item's ID or file name.
    DownloadProgress {
        id: String,
        label: String,
        status: DownloadStatus,
        downloaded_bytes: u64,
        total_bytes: u64,
        error: Option<String>,
    },
    /// An agent called a tool, or one of its jobs was refused.
    AgentCalled(crate::mcp::calls::AgentCalls),
    McpStatusChanged {
        endpoint: Option<String>,
        error: Option<String>,
    },
    /// A one-line message for the user from work that has no screen of its own.
    Notice {
        message: String,
        /// Stays until the user closes it, who may be in another app right now
        #[serde(default)]
        lasting: bool,
        /// A loaded model the user can unload right from the notice
        #[serde(default)]
        unload_model: Option<String>,
    },
    /// A test was saved, changed or run, or a run of the test set began or ended.
    TestSetUpdated,
    ResyncRequired {
        reason: String,
    },
}

impl AppEvent {
    pub fn notice(message: impl Into<String>) -> Self {
        Self::Notice {
            message: message.into(),
            lasting: false,
            unload_model: None,
        }
    }

    pub fn lasting_notice(message: impl Into<String>) -> Self {
        Self::Notice {
            message: message.into(),
            lasting: true,
            unload_model: None,
        }
    }
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<AppEvent>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn publish(&self, event: AppEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.tx.subscribe()
    }
}
