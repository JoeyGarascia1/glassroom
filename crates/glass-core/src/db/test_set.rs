//! The jobs the user picked to test models with, and what models answered to them. They stand on
//! their own, so deleting or retrying the chat they came from doesn't touch them.
use super::Database;
use crate::files::AttachedFile;
use crate::provider::Reasoning;
use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Right,
    Wrong,
}

impl Mark {
    fn as_str(self) -> &'static str {
        match self {
            Mark::Right => "right",
            Mark::Wrong => "wrong",
        }
    }

    fn read(text: Option<String>) -> Option<Self> {
        match text.as_deref() {
            Some("right") => Some(Mark::Right),
            Some("wrong") => Some(Mark::Wrong),
            _ => None,
        }
    }
}

const TRAINING: &str = "training";

/// The same words, whatever the spacing and capitals. Anything else is for the user to judge.
pub fn same(a: &str, b: &str) -> bool {
    let words = |s: &str| s.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
    words(a) == words(b)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestCase {
    /// The ID of the answer it was made from
    pub id: String,
    pub created_at: String,
    /// Who wrote the task: "me", "claude" and so on. What another company's model wrote may not be
    /// used for everything
    pub origin: String,
    pub task: String,
    /// Notes that came with the task
    pub context: Option<String>,
    #[serde(skip)]
    pub files: Vec<AttachedFile>,
    /// Names of the files, for the window
    pub file_labels: Vec<String>,
    pub model_id: Option<String>,
    /// How much thinking the task asked for, if it did
    pub reasoning: Option<Reasoning>,
    pub answer: String,
    /// What the model thought before it. Can't be had again later, and an example for training
    /// without it teaches a model not to think. Like the files only in the export
    #[serde(skip)]
    pub thinking: Option<String>,
    /// How much it was set to think, in the model's own words
    #[serde(skip)]
    pub thinking_level: Option<String>,
    /// The right answer, once the user confirmed or wrote it
    pub expected: Option<String>,
    /// An example for training. A model that has seen the answer can't be compared by it any more,
    /// so a job is for one or the other
    pub for_training: bool,
    /// Newest first
    pub runs: Vec<TestRun>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestRun {
    pub id: String,
    pub case_id: String,
    pub created_at: String,
    pub model_id: String,
    pub reasoning: Option<String>,
    pub answer: String,
    #[serde(skip)]
    pub thinking: Option<String>,
    /// Also there if nobody asked for one, unlike `reasoning`
    #[serde(skip)]
    pub thinking_level: Option<String>,
    pub error: Option<String>,
    pub total_ms: i64,
    pub mark: Option<Mark>,
    /// See `ModelInfo::weights`
    #[serde(default)]
    pub weights: Option<String>,
}

impl Database {
    pub async fn mark_answer(&self, message_id: &str, mark: Option<Mark>) -> Result<()> {
        sqlx::query("UPDATE messages SET mark = ? WHERE id = ? AND role = 'assistant'")
            .bind(mark.map(Mark::as_str))
            .bind(message_id)
            .execute(&self.pool)
            .await?;
        let case: Option<(String, Option<String>)> =
            sqlx::query_as("SELECT answer, expected FROM test_cases WHERE id = ?")
                .bind(message_id)
                .fetch_optional(&self.pool)
                .await?;
        match case {
            Some((answer, None)) if mark == Some(Mark::Right) => {
                self.set_expected(message_id, Some(&answer)).await
            }
            // Taken back, so other models must not be judged by it any more
            Some((answer, Some(expected))) if mark != Some(Mark::Right) && answer == expected => {
                self.set_expected(message_id, None).await
            }
            _ => Ok(()),
        }
    }

    /// The chat an answer belongs to.
    pub async fn chat_of_message(&self, message_id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT chat_id FROM messages WHERE id = ?")
            .bind(message_id)
            .fetch_optional(&self.pool)
            .await?)
    }

    /// False if this job is in the test set already.
    pub async fn add_test(&self, case: &TestCase) -> Result<bool> {
        let done = sqlx::query(
            r#"
            INSERT INTO test_cases (id, created_at, origin, task, files_json, model_id, reasoning, answer, expected, context, use_for, thinking, thinking_level)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO NOTHING
            "#,
        )
        .bind(&case.id)
        .bind(&case.created_at)
        .bind(&case.origin)
        .bind(&case.task)
        .bind(serde_json::to_string(&case.files)?)
        .bind(&case.model_id)
        .bind(case.reasoning.map(Reasoning::as_str))
        .bind(&case.answer)
        .bind(&case.expected)
        .bind(&case.context)
        .bind(case.for_training.then_some(TRAINING))
        .bind(&case.thinking)
        .bind(&case.thinking_level)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn list_tests(&self) -> Result<Vec<TestCase>> {
        let mut runs: HashMap<String, Vec<TestRun>> = HashMap::new();
        for r in sqlx::query("SELECT * FROM test_runs ORDER BY created_at DESC")
            .fetch_all(&self.pool)
            .await?
        {
            let run = TestRun {
                id: r.get("id"),
                case_id: r.get("case_id"),
                created_at: r.get("created_at"),
                model_id: r.get("model_id"),
                reasoning: r.get("reasoning"),
                answer: r.get("answer"),
                thinking: r.get("thinking"),
                thinking_level: r.get("thinking_level"),
                error: r.get("error"),
                total_ms: r.get("total_ms"),
                mark: Mark::read(r.get("mark")),
                weights: r.get("weights"),
            };
            runs.entry(run.case_id.clone()).or_default().push(run);
        }
        let rows = sqlx::query("SELECT * FROM test_cases ORDER BY created_at DESC")
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|r| {
                let id: String = r.get("id");
                let files: Vec<AttachedFile> =
                    serde_json::from_str(&r.get::<String, _>("files_json"))?;
                Ok(TestCase {
                    runs: runs.remove(&id).unwrap_or_default(),
                    id,
                    created_at: r.get("created_at"),
                    origin: r.get("origin"),
                    task: r.get("task"),
                    file_labels: files.iter().map(AttachedFile::label).collect(),
                    files,
                    model_id: r.get("model_id"),
                    reasoning: Reasoning::read(r.get("reasoning")),
                    answer: r.get("answer"),
                    thinking: r.get("thinking"),
                    thinking_level: r.get("thinking_level"),
                    expected: r.get("expected"),
                    context: r.get("context"),
                    for_training: r.get::<Option<&str>, _>("use_for") == Some(TRAINING),
                })
            })
            .collect()
    }

    /// Answers that counted by themselves, because they had the words of the old right answer, are
    /// judged again.
    /// The files of one job, as they were when it was saved.
    pub async fn test_files(&self, case_id: &str) -> Result<Vec<AttachedFile>> {
        let saved: String = sqlx::query_scalar("SELECT files_json FROM test_cases WHERE id = ?")
            .bind(case_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(serde_json::from_str(&saved)?)
    }

    pub async fn set_expected(&self, case_id: &str, expected: Option<&str>) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let before: Option<Option<String>> =
            sqlx::query_scalar("SELECT expected FROM test_cases WHERE id = ?")
                .bind(case_id)
                .fetch_optional(&mut *tx)
                .await?;
        let before = before.flatten();
        sqlx::query("UPDATE test_cases SET expected = ? WHERE id = ?")
            .bind(expected)
            .bind(case_id)
            .execute(&mut *tx)
            .await?;
        let runs: Vec<(String, String, Option<String>)> =
            sqlx::query_as("SELECT id, answer, mark FROM test_runs WHERE case_id = ? AND error IS NULL")
                .bind(case_id)
                .fetch_all(&mut *tx)
                .await?;
        for (id, answer, mark) in runs {
            let fits = |right: Option<&str>| right.is_some_and(|r| same(r, &answer));
            let mark = match Mark::read(mark) {
                Some(Mark::Right) if fits(before.as_deref()) && !fits(expected) => None,
                None if fits(expected) => Some(Mark::Right),
                _ => continue,
            };
            sqlx::query("UPDATE test_runs SET mark = ? WHERE id = ?")
                .bind(mark.map(Mark::as_str))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn use_test_for_training(&self, case_id: &str, yes: bool) -> Result<()> {
        sqlx::query("UPDATE test_cases SET use_for = ? WHERE id = ?")
            .bind(yes.then_some(TRAINING))
            .bind(case_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_test(&self, case_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM test_cases WHERE id = ?")
            .bind(case_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Keeps the answer unless the test was deleted meanwhile. A model that is run again replaces
    /// its earlier answer to the same test, and the same words keep their mark. False if it failed
    /// and there is an earlier answer: that one stays, unless it came from an earlier version.
    pub async fn add_test_run(&self, run: &TestRun) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let before: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT answer, mark, weights FROM test_runs WHERE case_id = ? AND model_id = ? AND error IS NULL",
        )
        .bind(&run.case_id)
        .bind(&run.model_id)
        .fetch_optional(&mut *tx)
        .await?;
        let same_version = |old: &Option<String>| {
            old.is_none() || run.weights.is_none() || *old == run.weights
        };
        if run.error.is_some() && before.as_ref().is_some_and(|(.., old)| same_version(old)) {
            return Ok(false);
        }
        let kept = before.filter(|(answer, ..)| same(answer, &run.answer));
        let mark = run.mark.or_else(|| Mark::read(kept?.1));
        sqlx::query("DELETE FROM test_runs WHERE case_id = ? AND model_id = ?")
            .bind(&run.case_id)
            .bind(&run.model_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            r#"
            INSERT INTO test_runs (id, case_id, created_at, model_id, reasoning, answer, error, total_ms, mark, weights, thinking, thinking_level)
            SELECT ?, id, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? FROM test_cases WHERE id = ?
            "#,
        )
        .bind(&run.id)
        .bind(Utc::now().to_rfc3339())
        .bind(&run.model_id)
        .bind(&run.reasoning)
        .bind(&run.answer)
        .bind(&run.error)
        .bind(run.total_ms)
        .bind(mark.map(Mark::as_str))
        .bind(&run.weights)
        .bind(&run.thinking)
        .bind(&run.thinking_level)
        .bind(&run.case_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn mark_test_run(&self, run_id: &str, mark: Option<Mark>) -> Result<()> {
        sqlx::query("UPDATE test_runs SET mark = ? WHERE id = ?")
            .bind(mark.map(Mark::as_str))
            .bind(run_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_new_version_does_not_inherit_the_old_answer() {
        let dir = std::env::temp_dir().join(format!("glassroom_versions_{}", uuid::Uuid::new_v4()));
        let db = Database::connect(&dir.join("glassroom.db")).await.unwrap();
        db.add_test(&TestCase {
            id: "job".into(),
            created_at: String::new(),
            origin: "me".into(),
            task: "Capital of France?".into(),
            context: None,
            files: Vec::new(),
            file_labels: Vec::new(),
            model_id: None,
            reasoning: None,
            answer: "Paris".into(),
            thinking: None,
            thinking_level: None,
            expected: None,
            for_training: false,
            runs: Vec::new(),
        })
        .await
        .unwrap();
        let run = |id: &str, weights: Option<&str>, error: Option<&str>| TestRun {
            id: id.into(),
            case_id: "job".into(),
            created_at: String::new(),
            model_id: "my-tune".into(),
            reasoning: None,
            answer: if error.is_some() { "" } else { "It is Paris" }.into(),
            thinking: None,
            thinking_level: None,
            error: error.map(Into::into),
            total_ms: 1,
            mark: None,
            weights: weights.map(Into::into),
        };
        let now = async || db.list_tests().await.unwrap().remove(0).runs.remove(0);

        assert!(db.add_test_run(&run("1", Some("v1"), None)).await.unwrap());
        db.mark_test_run("1", Some(Mark::Right)).await.unwrap();
        // The same version failed this time: its answer stays
        assert!(!db.add_test_run(&run("2", Some("v1"), Some("too long"))).await.unwrap());
        assert_eq!((now().await.id.as_str(), now().await.mark), ("1", Some(Mark::Right)));
        // So it is where the version can't be told
        assert!(!db.add_test_run(&run("3", None, Some("too long"))).await.unwrap());
        // A new version that fails has no answer, whatever the old one said
        assert!(db.add_test_run(&run("4", Some("v2"), Some("too long"))).await.unwrap());
        let failed = now().await;
        assert_eq!((failed.id.as_str(), failed.mark, failed.weights.as_deref()), ("4", None, Some("v2")));
        db.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
