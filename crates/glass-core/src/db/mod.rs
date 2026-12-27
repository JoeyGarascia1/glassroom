pub mod backup;
pub mod test_set;

use crate::telemetry::HourlyActivityPoint;
use anyhow::{Context, Result, anyhow};
use chrono::{Duration, NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow, SqliteSynchronous,
};
use sqlx::{Connection, Row, SqliteConnection, SqlitePool};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::watch;
use tokio::task::AbortHandle;

const SCHEMA_SQL: &str = include_str!("schema.sql");

/// Raise this with every migration, so a backup is made first.
const SCHEMA_VERSION: i64 = 9;

/// What an answer says that was cut off because the app stopped.
pub const INTERRUPTED: &str = "GLASSROOM closed before this answer was finished.";

/// Shorter texts are read in no time, and starting up takes most of it.
const READING_MIN_TOKENS: u32 = 2000;
/// A wait worth announcing.
const READING_MIN_MS: u64 = 10_000;

/// Chats per sidebar page. Older ones load on request.
pub const CHAT_PAGE_SIZE: i64 = 200;

fn row_to_chat(r: &SqliteRow) -> ChatRecord {
    ChatRecord {
        id: r.get("id"),
        title: r.get("title"),
        origin: r.get("origin"),
        sender_label: r.get("sender_label"),
        folder_id: r.get("folder_id"),
        model_id: r.get("model_id"),
        lm_response_id: r.get("lm_response_id"),
        status: r.get("status"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRecord {
    pub id: String,
    pub title: String,
    pub origin: String,
    pub sender_label: Option<String>,
    pub folder_id: Option<String>,
    pub model_id: String,
    pub lm_response_id: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageBlockRecord {
    pub id: String,
    pub message_id: String,
    pub seq_index: i64,
    pub block_type: String,
    pub content: String,
    pub metadata_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageRecord {
    pub id: String,
    pub chat_id: String,
    pub role: String,
    pub created_at: String,
    pub tok_per_sec: Option<f64>,
    pub ttft_ms: Option<i64>,
    pub prompt_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    /// The model that wrote this answer. Unknown for answers from before version 5.
    pub model_id: Option<String>,
    /// How the answer ended: completed, failed or cancelled
    pub outcome: Option<String>,
    /// What the user thinks of the answer: right or wrong
    pub mark: Option<String>,
    pub blocks: Vec<MessageBlockRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatDetail {
    pub chat: ChatRecord,
    pub messages: Vec<MessageRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelTelemetrySummary {
    pub avg_tok_per_sec: f32,
    pub avg_ttft_ms: u32,
    pub total_runs: u32,
    pub tok_history: Vec<f32>,
    pub ttft_history_ms: Vec<u32>,
}

pub struct Database {
    pool: SqlitePool,
    path: PathBuf,
    check: Check,
    backups: PathBuf,
    stats_version: AtomicU64,
}

/// Copies `chats` into a table with the current CHECK constraints.
///
/// `foreign_keys` is per connection, so the whole rebuild is pinned to one: on any other pooled
/// connection `DROP TABLE chats` would cascade and delete every message.
async fn rebuild_chats_table(pool: &SqlitePool) -> Result<()> {
    let mut conn = pool.acquire().await?;
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *conn)
        .await?;
    sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
    let rebuilt: Result<()> = async {
        let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chats")
            .fetch_one(&mut *conn)
            .await?;
        for stmt in [
            "DROP TABLE IF EXISTS chats_rebuild",
            r#"
            CREATE TABLE chats_rebuild (
                id TEXT PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                origin TEXT NOT NULL CHECK (origin IN ('me', 'voice', 'neon', 'claude', 'agent')),
                sender_label TEXT,
                folder_id TEXT,
                model_id TEXT NOT NULL,
                lm_response_id TEXT,
                status TEXT NOT NULL DEFAULT 'idle' CHECK (status IN ('idle', 'queued', 'loading', 'thinking', 'tool_running', 'streaming', 'completed', 'failed', 'cancelled')),
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            )
            "#,
            r#"
            INSERT INTO chats_rebuild (id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at)
            SELECT id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at FROM chats
            "#,
            "DROP TABLE chats",
            "ALTER TABLE chats_rebuild RENAME TO chats",
            "CREATE INDEX IF NOT EXISTS idx_chats_updated_at ON chats(updated_at DESC)",
            "CREATE INDEX IF NOT EXISTS idx_chats_origin ON chats(origin)",
        ] {
            sqlx::query(stmt).execute(&mut *conn).await?;
        }
        let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chats")
            .fetch_one(&mut *conn)
            .await?;
        if after != before {
            return Err(anyhow!("chat migration copied {after} of {before} chats"));
        }
        Ok(())
    }
    .await;

    let finish = if rebuilt.is_ok() { "COMMIT" } else { "ROLLBACK" };
    let finished = sqlx::query(finish).execute(&mut *conn).await;
    let _ = sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&mut *conn)
        .await;
    rebuilt?;
    finished?;
    Ok(())
}

async fn add_column(pool: &SqlitePool, table: &str, column: &str) -> Result<()> {
    let present: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM pragma_table_info(?) WHERE name = ?")
            .bind(table)
            .bind(column)
            .fetch_one(pool)
            .await?;
    if present == 0 {
        sqlx::query(&format!("ALTER TABLE {table} ADD COLUMN {column} TEXT"))
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Up to this size the whole file is checked before anything uses it, which takes about a tenth of
/// a second. A larger one is checked while the window opens: a year of chats would take many
/// seconds.
const CHECKED_FIRST_BYTES: u64 = 20_000_000;

/// The check of a large file, on a connection of its own so that nothing waits for it.
struct Check {
    /// `None` until it is known whether the file is sound; an error holds the reason
    verdict: watch::Receiver<Option<Result<(), String>>>,
    task: Option<AbortHandle>,
}

impl Check {
    fn passed() -> Self {
        Self { verdict: watch::channel(Some(Ok(()))).1, task: None }
    }

    fn start(opts: SqliteConnectOptions) -> Self {
        let (tell, verdict) = watch::channel(None);
        let task = tokio::spawn(async move {
            let checked = async {
                let mut db = SqliteConnection::connect_with(&opts).await?;
                backup::check_health(&mut db).await?;
                anyhow::Ok(())
            };
            let checked = checked.await.map_err(|err| format!("{err:#}"));
            tell.send_replace(Some(checked));
        });
        Self { verdict, task: Some(task.abort_handle()) }
    }
}

impl Database {
    pub async fn connect(path: &Path) -> Result<Self> {
        Self::open(path, CHECKED_FIRST_BYTES).await
    }

    /// Checks the file first if it has at most `check_first` bytes, otherwise meanwhile. See
    /// `is_sound`.
    pub async fn open(path: &Path, check_first: u64) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        let has_data = size > 0;
        let backups = backup::folder(path);
        if !has_data {
            backup::refuse_missing(path)?;
        }

        let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(std::time::Duration::from_secs(5))
            .pragma("cache_size", "-32000")
            .pragma("temp_store", "MEMORY");

        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(opts.clone())
            .await?;

        let mut check = Check::passed();
        if has_data {
            let version: i64 = sqlx::query_scalar("PRAGMA user_version")
                .fetch_one(&pool)
                .await?;
            // An upgrade changes the whole file, so it never starts on one that wasn't checked
            if version < SCHEMA_VERSION || size <= check_first {
                backup::check_health(&pool).await?;
            } else {
                check = Check::start(opts);
            }
            if version < SCHEMA_VERSION {
                backup::before_upgrade(&pool, &backups, SCHEMA_VERSION)
                    .await
                    .context("the backup before an upgrade failed")?;
            }
        }

        // Execute schema DDL statements individually
        for stmt in SCHEMA_SQL.split(';') {
            let trimmed = stmt.trim();
            if trimmed.is_empty() {
                continue;
            }
            sqlx::query(trimmed).execute(&pool).await?;
        }

        // Structured versioned migrations via PRAGMA user_version
        let user_version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&pool)
            .await
            .unwrap_or(0);

        if user_version < 1 {
            // Add sender_label column if absent on pre-v1 databases
            let has_sender_label: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pragma_table_info('chats') WHERE name = 'sender_label'",
            )
            .fetch_one(&pool)
            .await
            .unwrap_or(0);
            if has_sender_label == 0 {
                sqlx::query("ALTER TABLE chats ADD COLUMN sender_label TEXT")
                    .execute(&pool)
                    .await?;
            }
            sqlx::query("PRAGMA user_version = 1").execute(&pool).await?;
        }

        if user_version < 4 {
            // v2 added the 'cancelled' status, v3 the 'agent' origin (any MCP client that isn't
            // Antigravity or Claude), v4 the 'queued' status. SQLite can't alter a CHECK, so the
            // table is rebuilt once.
            let table_sql: String = sqlx::query_scalar(
                "SELECT COALESCE(sql, '') FROM sqlite_master WHERE type = 'table' AND name = 'chats'",
            )
            .fetch_one(&pool)
            .await
            .unwrap_or_default();

            if !table_sql.is_empty()
                && !["'cancelled'", "'agent'", "'queued'"]
                    .iter()
                    .all(|value| table_sql.contains(value))
            {
                rebuild_chats_table(&pool).await?;
            }
            sqlx::query("PRAGMA user_version = 4").execute(&pool).await?;
        }

        if user_version < 5 {
            // Which model wrote an answer and how it ended: a chat can change its model
            for column in ["model_id", "outcome"] {
                add_column(&pool, "messages", column).await?;
            }
            sqlx::query("PRAGMA user_version = 5").execute(&pool).await?;
        }

        if user_version < 6 {
            // The tables of the test set were made above
            add_column(&pool, "messages", "mark").await?;
            sqlx::query("PRAGMA user_version = 6").execute(&pool).await?;
        }

        if user_version < 7 {
            // How much thinking a test asks for
            add_column(&pool, "test_cases", "reasoning").await?;
            sqlx::query("PRAGMA user_version = 7").execute(&pool).await?;
        }

        if user_version < 8 {
            // Notes to a task go to the model first, and a job is either for comparing models or
            // for training one
            for column in ["context", "use_for"] {
                add_column(&pool, "test_cases", column).await?;
            }
            sqlx::query("PRAGMA user_version = 8").execute(&pool).await?;
        }

        if user_version < 9 {
            // Full-text search tables (FTS5) + triggers + expression/composite indexes for fast
            // history search and job_id lookup at scale on 128 GB Macs.
            let stmts = [
                r#"CREATE VIRTUAL TABLE IF NOT EXISTS chats_fts USING fts5(
                    chat_id UNINDEXED, title, model_id, origin, sender_label,
                    tokenize='unicode61 remove_diacritics 2'
                )"#,
                r#"CREATE VIRTUAL TABLE IF NOT EXISTS blocks_fts USING fts5(
                    block_id UNINDEXED, chat_id UNINDEXED, content,
                    tokenize='unicode61 remove_diacritics 2'
                )"#,
                r#"CREATE TRIGGER IF NOT EXISTS chats_fts_ai AFTER INSERT ON chats BEGIN
                    INSERT INTO chats_fts(chat_id, title, model_id, origin, sender_label)
                    VALUES (new.id, new.title, new.model_id, new.origin, COALESCE(new.sender_label, ''));
                END"#,
                r#"CREATE TRIGGER IF NOT EXISTS chats_fts_ad AFTER DELETE ON chats BEGIN
                    DELETE FROM chats_fts WHERE chat_id = old.id;
                END"#,
                r#"CREATE TRIGGER IF NOT EXISTS chats_fts_au AFTER UPDATE OF title, model_id, origin, sender_label ON chats BEGIN
                    DELETE FROM chats_fts WHERE chat_id = old.id;
                    INSERT INTO chats_fts(chat_id, title, model_id, origin, sender_label)
                    VALUES (new.id, new.title, new.model_id, new.origin, COALESCE(new.sender_label, ''));
                END"#,
                r#"CREATE TRIGGER IF NOT EXISTS blocks_fts_ai AFTER INSERT ON message_blocks
                WHEN new.block_type = 'text' BEGIN
                    INSERT INTO blocks_fts(block_id, chat_id, content)
                    SELECT new.id, m.chat_id, new.content FROM messages m WHERE m.id = new.message_id;
                END"#,
                r#"CREATE TRIGGER IF NOT EXISTS blocks_fts_ad AFTER DELETE ON message_blocks
                WHEN old.block_type = 'text' BEGIN
                    DELETE FROM blocks_fts WHERE block_id = old.id;
                END"#,
                r#"CREATE TRIGGER IF NOT EXISTS blocks_fts_au AFTER UPDATE OF content ON message_blocks
                WHEN new.block_type = 'text' BEGIN
                    DELETE FROM blocks_fts WHERE block_id = old.id;
                    INSERT INTO blocks_fts(block_id, chat_id, content)
                    SELECT new.id, m.chat_id, new.content FROM messages m WHERE m.id = new.message_id;
                END"#,
                "DELETE FROM chats_fts",
                r#"INSERT INTO chats_fts(chat_id, title, model_id, origin, sender_label)
                   SELECT id, title, model_id, origin, COALESCE(sender_label, '') FROM chats"#,
                "DELETE FROM blocks_fts",
                r#"INSERT INTO blocks_fts(block_id, chat_id, content)
                   SELECT b.id, m.chat_id, b.content
                   FROM message_blocks b JOIN messages m ON m.id = b.message_id
                   WHERE b.block_type = 'text'"#,
                r#"CREATE INDEX IF NOT EXISTS idx_blocks_job_id
                   ON message_blocks (json_extract(metadata_json, '$.job_id'))
                   WHERE json_extract(metadata_json, '$.job_id') IS NOT NULL"#,
            ];
            for stmt in stmts {
                sqlx::query(stmt).execute(&pool).await?;
            }
            sqlx::query("PRAGMA user_version = 9").execute(&pool).await?;
        }

        Ok(Self {
            pool,
            path: path.to_path_buf(),
            check,
            backups,
            stats_version: AtomicU64::new(0),
        })
    }

    pub fn backups_dir(&self) -> &Path {
        &self.backups
    }

    /// Waits until the file is checked. An error says that it is damaged: the app must close.
    pub async fn is_sound(&self) -> Result<(), backup::ChatsUnreadable> {
        let mut verdict = self.check.verdict.clone();
        let checked = match verdict.wait_for(Option::is_some).await {
            Ok(known) => known.clone(),
            // The check was given up because the app is closing
            Err(_) => None,
        };
        match checked {
            Some(Err(reason)) => {
                Err(backup::explain_failure(&self.path, &anyhow::anyhow!(reason), true))
            }
            _ => Ok(()),
        }
    }

    /// Makes `today`'s backup and returns its path, or `None` if there is one already. Never from
    /// a damaged file, whose copy would push out a good one.
    pub async fn back_up(&self, today: NaiveDate) -> Result<Option<PathBuf>> {
        self.is_sound().await?;
        backup::daily(&self.pool, &self.backups, today).await
    }

    /// Changes whenever a run is recorded, so callers can cache the telemetry aggregates.
    pub fn stats_version(&self) -> u64 {
        self.stats_version.load(Ordering::Relaxed)
    }

    /// Marks chats that were still running when the app stopped as failed, and says so in the
    /// answer that was cut off.
    pub async fn reconcile_stale_statuses(&self) -> Result<u64> {
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            r#"
            INSERT INTO message_blocks (id, message_id, seq_index, block_type, content, metadata_json)
            SELECT lower(hex(randomblob(16))), m.id,
                   (SELECT COALESCE(MAX(seq_index) + 1, 0) FROM message_blocks WHERE message_id = m.id),
                   'text', ?, '{"error":true}'
            FROM chats c
            JOIN messages m ON m.id = (
                SELECT id FROM messages WHERE chat_id = c.id ORDER BY created_at DESC, rowid DESC LIMIT 1
            )
            WHERE m.role = 'assistant'
              AND c.status IN ('queued', 'loading', 'thinking', 'tool_running', 'streaming')
            "#,
        )
        .bind(format!("**Error:** {INTERRUPTED}"))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            r#"
            UPDATE messages SET outcome = 'failed'
            WHERE role = 'assistant' AND outcome IS NULL AND id IN (
                SELECT (SELECT id FROM messages WHERE chat_id = c.id ORDER BY created_at DESC, rowid DESC LIMIT 1)
                FROM chats c
                WHERE c.status IN ('queued', 'loading', 'thinking', 'tool_running', 'streaming')
            )
            "#,
        )
        .execute(&mut *tx)
        .await?;
        let res = sqlx::query(
            r#"
            UPDATE chats
            SET status = 'failed', updated_at = ?
            WHERE status IN ('queued', 'loading', 'thinking', 'tool_running', 'streaming')
            "#,
        )
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(res.rows_affected())
    }

    pub async fn shutdown(&self) {
        if let Some(task) = &self.check.task {
            task.abort();
        }
        if let Err(err) = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE);")
            .execute(&self.pool)
            .await
        {
            tracing::warn!("SQLite WAL checkpoint warning: {err}");
        }
        self.pool.close().await;
    }

    pub async fn create_chat(
        &self,
        id: &str,
        title: &str,
        origin: &str,
        sender_label: Option<&str>,
        folder_id: Option<&str>,
        model_id: &str,
        status: &str,
    ) -> Result<ChatRecord> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            r#"
            INSERT INTO chats (id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, NULL, ?, ?, ?)
            "#,
        )
        .bind(id)
        .bind(title)
        .bind(origin)
        .bind(sender_label)
        .bind(folder_id)
        .bind(model_id)
        .bind(status)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        Ok(ChatRecord {
            id: id.to_string(),
            title: title.to_string(),
            origin: origin.to_string(),
            sender_label: sender_label.map(ToString::to_string),
            folder_id: folder_id.map(ToString::to_string),
            model_id: model_id.to_string(),
            lm_response_id: None,
            status: status.to_string(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub async fn update_chat_status(
        &self,
        chat_id: &str,
        status: &str,
        lm_response_id: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        if let Some(resp_id) = lm_response_id {
            sqlx::query(
                "UPDATE chats SET status = ?, lm_response_id = ?, updated_at = ? WHERE id = ?",
            )
            .bind(status)
            .bind(resp_id)
            .bind(&now)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        } else {
            sqlx::query("UPDATE chats SET status = ?, updated_at = ? WHERE id = ?")
                .bind(status)
                .bind(&now)
                .bind(chat_id)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    pub async fn update_chat_model(&self, chat_id: &str, model_id: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query("UPDATE chats SET model_id = ?, updated_at = ? WHERE id = ?")
            .bind(model_id)
            .bind(&now)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn update_chat_folder(
        &self,
        chat_id: &str,
        folder_id: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query("UPDATE chats SET folder_id = ?, updated_at = ? WHERE id = ?")
            .bind(folder_id)
            .bind(&now)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Leaves `updated_at` alone: a new name is no news about the chat.
    pub async fn rename_chat(&self, chat_id: &str, title: &str) -> Result<()> {
        let renamed = sqlx::query("UPDATE chats SET title = ? WHERE id = ?")
            .bind(title)
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        anyhow::ensure!(renamed.rows_affected() == 1, "that chat no longer exists");
        Ok(())
    }

    pub async fn delete_chat(&self, chat_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM chats WHERE id = ?")
            .bind(chat_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get_chat(&self, chat_id: &str) -> Result<Option<ChatRecord>> {
        let row = sqlx::query(
            "SELECT id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at FROM chats WHERE id = ?",
        )
        .bind(chat_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.as_ref().map(row_to_chat))
    }

    /// The most recent page of chats.
    pub async fn list_chats(&self) -> Result<Vec<ChatRecord>> {
        self.list_chats_page(0).await
    }

    pub async fn list_chats_page(&self, offset: u32) -> Result<Vec<ChatRecord>> {
        let rows = sqlx::query(
            "SELECT id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at FROM chats ORDER BY updated_at DESC, id LIMIT ? OFFSET ?",
        )
        .bind(CHAT_PAGE_SIZE)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(row_to_chat).collect())
    }

    /// How many chats each folder has. `None` stands for chats without one.
    pub async fn folder_counts(&self) -> Result<Vec<(Option<String>, u32)>> {
        Ok(sqlx::query_as("SELECT folder_id, COUNT(*) FROM chats GROUP BY folder_id")
            .fetch_all(&self.pool)
            .await?)
    }

    /// One page of the chats in a folder, newest first. Without a folder: those that are in none
    /// of the `known` ones.
    pub async fn list_folder_page(
        &self,
        folder: Option<&str>,
        known: &[String],
        offset: u32,
    ) -> Result<Vec<ChatRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at
            FROM chats
            WHERE CASE WHEN ?1 IS NOT NULL THEN folder_id = ?1
                  ELSE folder_id IS NULL OR folder_id NOT IN (SELECT value FROM json_each(?2)) END
            ORDER BY updated_at DESC, id LIMIT ?3 OFFSET ?4
            "#,
        )
        .bind(folder)
        .bind(serde_json::to_string(known)?)
        .bind(CHAT_PAGE_SIZE)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(row_to_chat).collect())
    }

    /// The chats agents started in which nothing runs any more, latest first.
    pub async fn finished_delegated_chats(&self, limit: u32) -> Result<Vec<ChatRecord>> {
        let rows = sqlx::query(
            "SELECT id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at FROM chats WHERE origin NOT IN ('me', 'voice') AND status IN ('idle', 'completed', 'failed', 'cancelled') ORDER BY updated_at DESC, id LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(row_to_chat).collect())
    }

    /// Searches every chat (not just the loaded page) by title, model, sender and message text.
    /// Uses FTS5 prefix indexing for instant search across large histories, falling back to `LIKE`
    /// for punctuation-only symbol queries.
    pub async fn search_chats(&self, query: &str) -> Result<Vec<ChatRecord>> {
        let q = query.trim();
        if q.is_empty() {
            return self.list_chats().await;
        }
        let is_plain_words = q
            .chars()
            .all(|c| c.is_alphanumeric() || c.is_whitespace() || c == '-');
        let fts_tokens: Vec<String> = if is_plain_words {
            q.split(|c: char| !c.is_alphanumeric())
                .filter(|t| !t.is_empty())
                .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
                .collect()
        } else {
            Vec::new()
        };

        if !fts_tokens.is_empty() {
            let fts_query = fts_tokens.join(" ");
            if let Ok(rows) = sqlx::query(
                r#"
                SELECT c.id, c.title, c.origin, c.sender_label, c.folder_id, c.model_id, c.lm_response_id, c.status, c.created_at, c.updated_at
                FROM chats c
                WHERE c.id IN (SELECT chat_id FROM chats_fts WHERE chats_fts MATCH ?1)
                   OR c.id IN (SELECT chat_id FROM blocks_fts WHERE blocks_fts MATCH ?1)
                ORDER BY c.updated_at DESC, c.id
                LIMIT ?2
                "#,
            )
            .bind(&fts_query)
            .bind(CHAT_PAGE_SIZE)
            .fetch_all(&self.pool)
            .await
            {
                return Ok(rows.iter().map(row_to_chat).collect());
            }
        }

        let escaped = q
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let like = format!("%{escaped}%");
        let rows = sqlx::query(
            r#"
            SELECT id, title, origin, sender_label, folder_id, model_id, lm_response_id, status, created_at, updated_at
            FROM chats c
            WHERE title LIKE ?1 ESCAPE '\' OR model_id LIKE ?1 ESCAPE '\' OR origin LIKE ?1 ESCAPE '\'
               OR COALESCE(sender_label, '') LIKE ?1 ESCAPE '\'
               OR EXISTS (
                    SELECT 1 FROM messages m JOIN message_blocks b ON b.message_id = m.id
                    WHERE m.chat_id = c.id AND b.block_type = 'text' AND b.content LIKE ?1 ESCAPE '\'
               )
            ORDER BY updated_at DESC, id
            LIMIT ?2
            "#,
        )
        .bind(&like)
        .bind(CHAT_PAGE_SIZE)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(row_to_chat).collect())
    }

    pub async fn insert_message(&self, id: &str, chat_id: &str, role: &str) -> Result<()> {
        self.insert_row(id, chat_id, role, None).await
    }

    /// An answer that `model_id` is about to write.
    pub async fn insert_answer(&self, id: &str, chat_id: &str, model_id: &str) -> Result<()> {
        self.insert_row(id, chat_id, "assistant", Some(model_id)).await
    }

    async fn insert_row(
        &self,
        id: &str,
        chat_id: &str,
        role: &str,
        model_id: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO messages (id, chat_id, role, created_at, model_id) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(chat_id)
        .bind(role)
        .bind(Utc::now().to_rfc3339())
        .bind(model_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// How an answer ended: completed, failed or cancelled.
    pub async fn set_outcome(&self, message_id: &str, outcome: &str) -> Result<()> {
        sqlx::query("UPDATE messages SET outcome = ? WHERE id = ?")
            .bind(outcome)
            .bind(message_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Deletes these messages with their blocks, all or none.
    pub async fn delete_messages(&self, ids: &[String]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for id in ids {
            sqlx::query("DELETE FROM messages WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// How long `model_id` will read the first message of a chat, from how fast it read others.
    /// None if that is short, if fewer than two others are known, or if the model has read this
    /// start before: LM Studio may still know it, and then nobody can say.
    pub async fn expected_reading_ms(
        &self,
        model_id: &str,
        message_id: &str,
        tokens: u32,
    ) -> Result<Option<u64>> {
        if tokens < READING_MIN_TOKENS {
            return Ok(None);
        }
        // What the model sees first: a file, else the notes, else the task
        let start = |id: &str| {
            format!(
                r#"COALESCE(
                    (SELECT substr(CAST(content AS BLOB), 1, 400) FROM message_blocks
                     WHERE message_id = {id} AND seq_index = 1),
                    (SELECT substr(CAST(content AS BLOB),
                            1 + COALESCE(json_extract(metadata_json, '$.context_at'), 0), 400)
                     FROM message_blocks WHERE message_id = {id} AND seq_index = 0),
                    x'')"#
            )
        };
        let own: Vec<u8> = sqlx::query_scalar(&format!("SELECT {}", start("?1")))
            .bind(message_id)
            .fetch_one(&self.pool)
            .await?;
        // Only first answers: for later ones the model read just the end
        let rows = sqlx::query(&format!(
            r#"
            SELECT prompt_tokens, ttft_ms, {} AS start,
                   EXISTS (SELECT 1 FROM message_blocks WHERE message_id = asked
                           AND json_extract(metadata_json, '$.replaces') IS NOT NULL) AS retried
            FROM (
                SELECT m.prompt_tokens, m.ttft_ms, m.created_at,
                       (SELECT q.id FROM messages q
                        WHERE q.chat_id = m.chat_id AND q.role <> 'assistant'
                        ORDER BY q.created_at LIMIT 1) AS asked
                FROM messages m
                WHERE m.role = 'assistant' AND m.model_id = ? AND m.outcome = 'completed'
                  AND m.prompt_tokens >= ? AND m.ttft_ms > 0
                  AND NOT EXISTS (SELECT 1 FROM messages e
                                  WHERE e.chat_id = m.chat_id AND e.role = 'assistant'
                                    AND e.created_at < m.created_at)
                ORDER BY m.created_at DESC LIMIT 100
            )
            ORDER BY created_at ASC
            "#,
            start("asked")
        ))
        .bind(model_id)
        .bind(READING_MIN_TOKENS)
        .fetch_all(&self.pool)
        .await?;

        let mut known: HashSet<Vec<u8>> = HashSet::new();
        // Tokens per millisecond, oldest first
        let mut speeds: Vec<f64> = Vec::new();
        for r in rows {
            let new = known.insert(r.get("start"));
            if new && !r.get::<bool, _>("retried") {
                let (tokens, ms): (i64, i64) = (r.get("prompt_tokens"), r.get("ttft_ms"));
                speeds.push(tokens as f64 / ms as f64);
            }
        }
        let mut latest = speeds.split_off(speeds.len().saturating_sub(12));
        if known.contains(&own) || latest.len() < 2 {
            return Ok(None);
        }
        latest.sort_by(f64::total_cmp);
        // The middle one; of two, the slower
        let ms = (f64::from(tokens) / latest[(latest.len() - 1) / 2]) as u64;
        Ok((ms >= READING_MIN_MS).then_some(ms))
    }

    /// Empties a message whose answer is written anew.
    pub async fn delete_blocks(&self, message_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM message_blocks WHERE message_id = ?")
            .bind(message_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn update_message_stats(
        &self,
        message_id: &str,
        tok_per_sec: f32,
        ttft_ms: u32,
        prompt_tokens: u32,
        output_tokens: u32,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE messages SET tok_per_sec = ?, ttft_ms = ?, prompt_tokens = ?, output_tokens = ? WHERE id = ?",
        )
        .bind(tok_per_sec as f64)
        .bind(ttft_ms as i64)
        .bind(prompt_tokens as i64)
        .bind(output_tokens as i64)
        .bind(message_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_block(&self, block: &MessageBlockRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO message_blocks (id, message_id, seq_index, block_type, content, metadata_json)
            VALUES (?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                block_type = excluded.block_type,
                content = excluded.content,
                metadata_json = excluded.metadata_json
            "#,
        )
        .bind(&block.id)
        .bind(&block.message_id)
        .bind(block.seq_index)
        .bind(&block.block_type)
        .bind(&block.content)
        .bind(&block.metadata_json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The chat and prompt message that started a delegated job, by the job ID stored with it.
    pub async fn find_job_prompt(&self, job_id: &str) -> Result<Option<(String, String)>> {
        let row = sqlx::query(
            r#"
            SELECT m.chat_id, m.id
            FROM messages m JOIN message_blocks b ON b.message_id = m.id
            WHERE m.role = 'orchestrator' AND json_valid(b.metadata_json)
              AND json_extract(b.metadata_json, '$.job_id') = ?
            LIMIT 1
            "#,
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| (r.get("chat_id"), r.get("id"))))
    }

    pub async fn get_chat_detail(&self, chat_id: &str) -> Result<Option<ChatDetail>> {
        let Some(chat) = self.get_chat(chat_id).await? else {
            return Ok(None);
        };

        let msg_rows = sqlx::query(
            "SELECT id, chat_id, role, created_at, tok_per_sec, ttft_ms, prompt_tokens, output_tokens, model_id, outcome, mark FROM messages WHERE chat_id = ? ORDER BY created_at ASC",
        )
        .bind(chat_id)
        .fetch_all(&self.pool)
        .await?;

        let block_rows = sqlx::query(
            r#"
            SELECT b.id, b.message_id, b.seq_index, b.block_type, b.content, b.metadata_json
            FROM message_blocks b
            INNER JOIN messages m ON m.id = b.message_id
            WHERE m.chat_id = ?
            ORDER BY b.seq_index ASC
            "#,
        )
        .bind(chat_id)
        .fetch_all(&self.pool)
        .await?;

        let mut blocks_by_msg: HashMap<String, Vec<MessageBlockRecord>> = HashMap::new();
        for br in block_rows {
            let message_id: String = br.get("message_id");
            blocks_by_msg
                .entry(message_id.clone())
                .or_default()
                .push(MessageBlockRecord {
                    id: br.get("id"),
                    message_id,
                    seq_index: br.get("seq_index"),
                    block_type: br.get("block_type"),
                    content: br.get("content"),
                    metadata_json: br.get("metadata_json"),
                });
        }

        let messages = msg_rows
            .into_iter()
            .map(|r| {
                let id: String = r.get("id");
                MessageRecord {
                    blocks: blocks_by_msg.remove(&id).unwrap_or_default(),
                    id,
                    chat_id: r.get("chat_id"),
                    role: r.get("role"),
                    created_at: r.get("created_at"),
                    tok_per_sec: r.get("tok_per_sec"),
                    ttft_ms: r.get("ttft_ms"),
                    prompt_tokens: r.get("prompt_tokens"),
                    output_tokens: r.get("output_tokens"),
                    model_id: r.get("model_id"),
                    outcome: r.get("outcome"),
                    mark: r.get("mark"),
                }
            })
            .collect();

        Ok(Some(ChatDetail { chat, messages }))
    }

    pub async fn record_model_stat(
        &self,
        model_id: &str,
        tok_per_sec: f32,
        ttft_ms: u32,
        context_used: u32,
        origin: &str,
        success: bool,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            r#"
            INSERT INTO model_stats_log (model_id, timestamp, tok_per_sec, ttft_ms, context_used, origin, success)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(model_id)
        .bind(&now)
        .bind(tok_per_sec as f64)
        .bind(ttft_ms as i64)
        .bind(context_used as i64)
        .bind(origin)
        .bind(if success { 1i64 } else { 0i64 })
        .execute(&self.pool)
        .await?;
        self.stats_version.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    pub async fn get_24h_activity(&self) -> Result<Vec<HourlyActivityPoint>> {
        let now = Utc::now();
        let cutoff = (now - Duration::hours(24)).to_rfc3339();
        let rows = sqlx::query(
            "SELECT timestamp, origin FROM model_stats_log WHERE timestamp >= ? ORDER BY timestamp ASC",
        )
        .bind(&cutoff)
        .fetch_all(&self.pool)
        .await?;

        let mut buckets: Vec<(u32, u32)> = vec![(0, 0); 24];
        for r in rows {
            let ts_raw: String = r.get("timestamp");
            let origin: String = r.get("origin");
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&ts_raw) {
                let dt_utc = dt.with_timezone(&Utc);
                let age_hours = (now - dt_utc).num_hours();
                if (0..24).contains(&age_hours) {
                    let idx = (23 - age_hours) as usize;
                    buckets[idx].0 += 1;
                    if crate::runner::is_delegated(&origin) {
                        buckets[idx].1 += 1;
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(24);
        for (i, (runs, orch)) in buckets.into_iter().enumerate() {
            let slot_time = now - Duration::hours((23 - i) as i64);
            out.push(HourlyActivityPoint {
                hour_label: format!("{:02}:00", slot_time.hour()),
                runs,
                orchestrator_runs: orch,
            });
        }
        Ok(out)
    }

    pub async fn get_all_model_telemetry(&self) -> Result<HashMap<String, ModelTelemetrySummary>> {
        // Aggregate true totals & averages per model across all successful rows (no shared LIMIT truncation)
        let agg_rows = sqlx::query(
            r#"
            SELECT model_id, COUNT(*) AS total_runs, AVG(tok_per_sec) AS avg_tps, AVG(ttft_ms) AS avg_ttft
            FROM model_stats_log
            WHERE success = 1
            GROUP BY model_id
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        // Fetch strictly the 12 most recent samples *per model* using window function
        let hist_rows = sqlx::query(
            r#"
            SELECT model_id, tok_per_sec, ttft_ms
            FROM (
                SELECT model_id, tok_per_sec, ttft_ms,
                       ROW_NUMBER() OVER (PARTITION BY model_id ORDER BY id DESC) AS rn
                FROM model_stats_log
                WHERE success = 1
            )
            WHERE rn <= 12
            ORDER BY model_id, rn DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut hist_map: HashMap<String, (Vec<f32>, Vec<u32>)> = HashMap::new();
        for r in hist_rows {
            let model_id: String = r.get("model_id");
            let tps: f64 = r.get("tok_per_sec");
            let ttft: i64 = r.get("ttft_ms");
            let entry = hist_map.entry(model_id).or_default();
            entry.0.push(tps as f32);
            entry.1.push(ttft.max(0) as u32);
        }

        let mut out = HashMap::new();
        for r in agg_rows {
            let model_id: String = r.get("model_id");
            let total_runs: i64 = r.get("total_runs");
            let avg_tps: f64 = r.get("avg_tps");
            let avg_ttft: f64 = r.get("avg_ttft");
            let (tok_history, ttft_history_ms) = hist_map.remove(&model_id).unwrap_or_default();
            out.insert(
                model_id,
                ModelTelemetrySummary {
                    avg_tok_per_sec: ((avg_tps as f32) * 10.0).round() / 10.0,
                    avg_ttft_ms: avg_ttft.max(0.0).round() as u32,
                    total_runs: total_runs.max(0) as u32,
                    tok_history,
                    ttft_history_ms,
                },
            );
        }
        Ok(out)
    }

    pub async fn get_all_ui_state(&self) -> Result<HashMap<String, serde_json::Value>> {
        let rows = sqlx::query("SELECT key, value_json FROM ui_state")
            .fetch_all(&self.pool)
            .await?;
        let mut out = HashMap::new();
        for r in rows {
            let k: String = r.get("key");
            let raw: String = r.get("value_json");
            if let Ok(val) = serde_json::from_str(&raw) {
                out.insert(k, val);
            }
        }
        Ok(out)
    }

    pub async fn set_ui_state(&self, key: &str, value: &serde_json::Value) -> Result<()> {
        let raw = serde_json::to_string(value)?;
        sqlx::query(
            r#"
            INSERT INTO ui_state (key, value_json) VALUES (?, ?)
            ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json
            "#,
        )
        .bind(key)
        .bind(raw)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
