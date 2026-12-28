//! Copies of the chat database: one a day, and one before every upgrade.
//!
//! They sit in `backups` beside the database. The app never puts one back by itself.
use anyhow::{Result, anyhow};
use chrono::NaiveDate;
use sqlx::{SqliteExecutor, SqlitePool};
use std::path::{Path, PathBuf};

const DAILY_KEPT: usize = 7;
const UPGRADES_KEPT: usize = 3;

pub fn folder(db_path: &Path) -> PathBuf {
    db_path.with_file_name("backups")
}

/// The database's own health check. A damaged one must not be used, and must not replace a good
/// backup.
pub(super) async fn check_health(db: impl SqliteExecutor<'_>) -> Result<()> {
    let verdict: String = sqlx::query_scalar("PRAGMA quick_check(1)")
        .fetch_one(db)
        .await?;
    if verdict != "ok" {
        // Several lines about pages and trees, which only help in the log
        tracing::error!("The database is damaged: {verdict}");
        return Err(anyhow!("the file is damaged"));
    }
    Ok(())
}

/// Today's copy, or `None` if there is one already.
pub(super) async fn daily(pool: &SqlitePool, dir: &Path, today: NaiveDate) -> Result<Option<PathBuf>> {
    if dir.join(format!("glassroom-{today}.db")).exists() {
        return Ok(None);
    }
    write(pool, dir, &today.to_string()).await.map(Some)
}

pub(super) async fn before_upgrade(pool: &SqlitePool, dir: &Path, version: i64) -> Result<PathBuf> {
    let today = chrono::Local::now().date_naive();
    write(pool, dir, &format!("{today}-before-v{version}")).await
}

async fn write(pool: &SqlitePool, dir: &Path, name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let finished = dir.join(format!("glassroom-{name}.db"));
    // Written under another name first, so a copy that was cut short never looks like a backup
    let partial = dir.join(format!("glassroom-{name}.partial"));
    remove_unfinished(dir);
    if partial.exists() {
        std::fs::remove_file(&partial)?;
    }
    if let Err(err) = copy_to(pool, &partial, &finished).await {
        // It can be as large as the database, and the disk may just have run full
        let _ = std::fs::remove_file(&partial);
        return Err(err);
    }
    remove_old(dir);
    Ok(finished)
}

async fn copy_to(pool: &SqlitePool, partial: &Path, finished: &Path) -> Result<()> {
    sqlx::query("VACUUM INTO ?")
        .bind(partial.to_string_lossy().as_ref())
        .execute(pool)
        .await?;
    std::fs::File::open(partial)?.sync_all()?;
    std::fs::rename(partial, finished)?;
    Ok(())
}

/// The date in the name, and whether it was made before an upgrade. Other files aren't ours.
fn parse_name(path: &Path) -> Option<(NaiveDate, bool)> {
    let name = path.file_name()?.to_str()?;
    let name = name.strip_prefix("glassroom-")?.strip_suffix(".db")?;
    let (date, upgrade) = match name.split_once("-before-v") {
        Some((date, _)) => (date, true),
        None => (name, false),
    };
    Some((date.parse().ok()?, upgrade))
}

/// Every backup, newest first.
fn list(dir: &Path) -> Vec<(NaiveDate, bool, PathBuf)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<_> = entries
        .filter_map(|e| {
            let (date, upgrade) = parse_name(&e.path())?;
            Some((date, upgrade, e.path()))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.2.cmp(&a.2)));
    found
}

/// Copies that were cut short, on any day. Only one GLASSROOM runs at a time, so none is still
/// being written.
fn remove_unfinished(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        // SQLite writes a journal beside it
        let unfinished = name.trim_end_matches("-journal").ends_with(".partial");
        if name.starts_with("glassroom-") && unfinished {
            if let Err(err) = std::fs::remove_file(entry.path()) {
                tracing::warn!("Could not remove the unfinished backup {name}: {err}");
            }
        }
    }
}

fn remove_old(dir: &Path) {
    for (upgrade, kept) in [(false, DAILY_KEPT), (true, UPGRADES_KEPT)] {
        let of_kind = list(dir).into_iter().filter(|b| b.1 == upgrade);
        for (_, _, path) in of_kind.skip(kept) {
            if let Err(err) = std::fs::remove_file(&path) {
                tracing::warn!("Could not remove the old backup {}: {err}", path.display());
            }
        }
    }
}

pub fn newest(dir: &Path) -> Option<(NaiveDate, PathBuf)> {
    list(dir).into_iter().next().map(|(date, _, path)| (date, path))
}

/// A database that isn't there although there are backups of it. Starting with an empty one would
/// look like a first start, and its own backups would push out the good ones within a week.
pub(super) fn refuse_missing(db_path: &Path) -> Result<()> {
    if newest(&folder(db_path)).is_none() {
        return Ok(());
    }
    let name = db_path.file_name().unwrap_or_default().to_string_lossy();
    Err(anyhow!("the file with them, {name}, is missing or empty"))
}

/// Why the chats can't be opened, in words for the user.
#[derive(Debug)]
pub struct ChatsUnreadable {
    message: String,
    pub newest_backup: Option<PathBuf>,
}

impl std::error::Error for ChatsUnreadable {}

impl std::fmt::Display for ChatsUnreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// `open` if the app was already running with them when the damage was found.
pub fn explain_failure(db_path: &Path, err: &anyhow::Error, open: bool) -> ChatsUnreadable {
    let newest = newest(&folder(db_path));
    let there = std::fs::metadata(db_path).is_ok_and(|m| m.len() > 0);
    let steps = match &newest {
        Some((day, path)) => {
            let place = db_path.parent().unwrap_or(db_path).display();
            let copy = format!(
                "Copy {} to {place} and name the copy glassroom.db.",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            let (steps, other_way) = if there {
                (
                    format!(
                        "1. Move glassroom.db out of {place} and keep it. Do the same with glassroom.db-wal and glassroom.db-shm if they are there.\n2. {copy}"
                    ),
                    "A damaged file can often be rescued with everything in it. Ask Claude first, or see \"Going back to a backup\" in the README.",
                )
            } else {
                (copy, "To start without any chats instead, move the folder \"backups\" somewhere else.")
            };
            format!(
                "The newest backup is from {day}. Chats and answers that came after it are not in it. To go back to it:\n{steps}\n\n{other_way}"
            )
        }
        None => "There is no backup yet.".to_string(),
    };
    let mut reason = format!("{err:#}");
    if ["not a database", "malformed"].iter().any(|words| reason.contains(words)) {
        tracing::error!("The database is damaged: {reason}");
        reason = "the file is damaged".to_string();
    }
    let what = if open {
        format!("Your chats can't be used: {reason}. GLASSROOM closes now, so that nothing more is written to it.")
    } else {
        format!("Your chats can't be opened: {reason}. Nothing was changed.")
    };
    ChatsUnreadable {
        message: format!("{what}\n\n{steps}"),
        newest_backup: newest.map(|(_, path)| path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_backup_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("glassroom_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        // The copy itself works, but its final name is taken by a folder
        std::fs::create_dir_all(dir.join("glassroom-2026-12-01.db/x")).unwrap();
        // The app was killed in the middle of an earlier one
        std::fs::write(dir.join("glassroom-2026-11-20.partial"), "half").unwrap();
        std::fs::write(dir.join("notes.partial"), "not ours").unwrap();
        assert!(write(&pool, &dir, "2026-12-01").await.is_err());
        assert!(!dir.join("glassroom-2026-12-01.partial").exists());
        assert!(!dir.join("glassroom-2026-11-20.partial").exists());
        assert!(dir.join("notes.partial").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_old_backups_of_the_same_kind_are_removed() {
        let dir = std::env::temp_dir().join(format!("glassroom_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let touch = |name: &str| std::fs::write(dir.join(name), "").unwrap();
        (1..=9).for_each(|day| touch(&format!("glassroom-2026-12-0{day}.db")));
        (1..=4).for_each(|v| touch(&format!("glassroom-2025-01-0{v}-before-v{v}.db")));
        touch("glassroom-keep-this.db");
        touch("notes.txt");
        remove_old(&dir);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(left.len(), 7 + 3 + 2, "{left:?}");
        assert!(!left.contains(&"glassroom-2026-12-02.db".to_string()));
        assert!(!left.contains(&"glassroom-2025-01-01-before-v1.db".to_string()));
        assert!(left.contains(&"glassroom-keep-this.db".to_string()));
        let (date, _) = newest(&dir).unwrap();
        assert_eq!(date.to_string(), "2026-12-09");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
