//! Writes one answer to the database and notices when that doesn't work.
use crate::db::{Database, MessageBlockRecord};
use std::sync::Arc;
use std::time::Duration;

const RETRY_AFTER: Duration = Duration::from_millis(300);

pub struct Saver {
    db: Arc<Database>,
    chat_id: String,
    /// The latest text of every block whose last write failed
    unsaved: Vec<MessageBlockRecord>,
    warned: bool,
}

impl Saver {
    pub fn new(db: Arc<Database>, chat_id: &str) -> Self {
        Self {
            db,
            chat_id: chat_id.to_string(),
            unsaved: Vec::new(),
            warned: false,
        }
    }

    pub async fn save(&mut self, block: &MessageBlockRecord) {
        let written = self.db.upsert_block(block).await;
        self.unsaved.retain(|b| b.id != block.id);
        if let Err(err) = written {
            self.unsaved.push(block.clone());
            // An answer is written several times a second
            if !std::mem::replace(&mut self.warned, true) {
                tracing::error!("Could not save part of chat {}: {err}", self.chat_id);
            }
        }
    }

    /// Drops what is still unsaved, because its answer is written anew.
    pub fn forget(&mut self) {
        self.unsaved.clear();
    }

    /// Writes what is still missing and the final status, twice if needed. Returns why something
    /// was lost, or `None` when everything is safe or the chat was deleted meanwhile.
    pub async fn finish(mut self, status: &str, response_id: Option<&str>) -> Option<String> {
        let mut problem = None;
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(RETRY_AFTER).await;
            }
            for block in std::mem::take(&mut self.unsaved) {
                self.save(&block).await;
            }
            let ended = self
                .db
                .update_chat_status(&self.chat_id, status, response_id)
                .await;
            problem = match ended {
                Err(err) => Some(err.to_string()),
                Ok(()) if !self.unsaved.is_empty() => Some("the database refused it".to_string()),
                Ok(()) => return None,
            };
            if matches!(self.db.get_chat(&self.chat_id).await, Ok(None)) {
                return None;
            }
        }
        if let Some(problem) = &problem {
            tracing::error!("Chat {} was not saved completely: {problem}", self.chat_id);
        }
        problem
    }
}
