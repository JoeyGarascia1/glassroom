//! The user's own jobs as a test for models: saved from a chat, run again on any model, exported on
//! request. A new model, a prompt or a fine-tune is judged by the same jobs.
use crate::GlassCore;
use crate::db::test_set::{Mark, TestCase, TestRun, same};
use crate::db::{ChatDetail, MessageBlockRecord};
use crate::events::AppEvent;
use crate::files::{self, AttachedFile};
use crate::provider::Reasoning;
use crate::roles;
use crate::runner::admission::MemoryState;
use crate::runner::{
    CancelledBy, StartTurnRequest, engine_is_gone, estimate_tokens, is_delegated, normalize_origin,
    split_notes,
};
use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// How far a run of the test set is.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestProgress {
    pub model_id: String,
    /// The one it is at, counted from 1
    pub at: usize,
    pub total: usize,
    /// Why that one hasn't started: `memory` or `slot`
    pub waits_for: Option<&'static str>,
}

/// Where the chat of the test that runs is noted, in case the app doesn't get to delete it
pub(crate) const TEST_CHAT_KEY: &str = "testChat";

pub(crate) struct Testing {
    stop: CancellationToken,
    progress: TestProgress,
}

/// What came of one test.
enum Ran {
    Saved,
    /// It failed, so the answer from an earlier run stays
    EarlierStays,
    Stopped,
}

fn meta(block: &MessageBlockRecord) -> Value {
    serde_json::from_str(&block.metadata_json).unwrap_or_default()
}

/// The job behind an answer. Only the first one of a chat stands on its own.
fn case_from(chat: &ChatDetail, answer_id: &str) -> Result<TestCase> {
    let at = chat.messages.iter().position(|m| m.id == answer_id);
    let at = at.ok_or_else(|| anyhow!("That answer is no longer in this chat."))?;
    if at != 1 {
        bail!("Only the first answer in a chat can become a test, because later ones depend on what came before.");
    }
    let (question, answer) = (&chat.messages[0], &chat.messages[at]);
    if answer.outcome.as_deref() != Some("completed") {
        bail!("Only a finished answer can become a test.");
    }
    if answer.blocks.iter().any(|b| meta(b)["mock"] == true) {
        bail!("This reply was invented by mock mode, so it can't become a test.");
    }
    let text = |blocks: &[MessageBlockRecord]| -> String {
        let plain = blocks.iter().filter(|b| {
            b.block_type == "text" && !meta(b)["file"].is_object() && meta(b)["error"] != true
        });
        plain.map(|b| b.content.trim()).collect::<Vec<_>>().join("\n").trim().to_string()
    };
    let files = question.blocks.iter().filter_map(|b| {
        let about = meta(b)["file"].take();
        let lines = || Some((about["lines"][0].as_u64()? as u32, about["lines"][1].as_u64()? as u32));
        Some(AttachedFile {
            path: about["path"].as_str()?.to_string(),
            lines: lines(),
            text: b.content.clone(),
            tokens: about["tokens"].as_u64().unwrap_or(0) as u32,
            part_of: about["part_of"].as_str().map(Into::into),
        })
    });
    let (files, said) = (files.collect::<Vec<_>>(), text(&answer.blocks));
    if said.is_empty() {
        bail!("There is no answer to compare with.");
    }
    let thoughts = answer.blocks.iter().filter(|b| b.block_type == "thought").map(|b| b.content.trim());
    let thinking = thoughts.collect::<Vec<_>>().join("\n");
    let level = answer.blocks.iter().find_map(|b| meta(b)["thinking_level"].as_str().map(Into::into));
    let notes = question.blocks.iter().find_map(split_notes);
    Ok(TestCase {
        id: answer.id.clone(),
        created_at: Utc::now().to_rfc3339(),
        origin: chat.chat.origin.clone(),
        task: notes.map_or_else(|| text(&question.blocks), |(task, _)| task.trim().to_string()),
        context: notes.map(|(_, notes)| notes.to_string()),
        file_labels: files.iter().map(AttachedFile::label).collect(),
        files,
        model_id: answer.model_id.clone(),
        reasoning: question
            .blocks
            .iter()
            .find_map(|b| Reasoning::read(meta(b)["reasoning"].as_str().map(ToString::to_string))),
        expected: (answer.mark.as_deref() == Some("right")).then(|| said.clone()),
        answer: said,
        thinking: Some(thinking).filter(|t| !t.is_empty()),
        thinking_level: level,
        for_training: false,
        runs: Vec::new(),
    })
}

/// One line of an exported test set, or of a file made for importing.
#[derive(Deserialize)]
struct Row {
    id: Option<String>,
    saved_at: Option<String>,
    task: String,
    context: Option<String>,
    #[serde(default)]
    task_written_by: String,
    thinking_asked_for: Option<String>,
    #[serde(default)]
    files: Vec<RowFile>,
    first_answer: Option<RowAnswer>,
    right_answer: Option<String>,
    use_for: Option<String>,
}

#[derive(Deserialize)]
struct RowFile {
    name: String,
    text: String,
    #[serde(default)]
    part_of: Option<String>,
}

#[derive(Default, Deserialize)]
struct RowAnswer {
    model: Option<String>,
    text: String,
    thinking: Option<String>,
    thinking_level: Option<String>,
}

/// `at` keeps the rows of a file without dates in their order.
fn case_from_row(row: Row, at: chrono::DateTime<Utc>) -> Result<TestCase> {
    let filled = |text: Option<String>| text.filter(|t| !t.trim().is_empty());
    if row.task.trim().is_empty() {
        bail!("it has no task");
    }
    let files: Vec<AttachedFile> = row
        .files
        .into_iter()
        .map(|file| {
            let (path, lines) = files::read_label(&file.name);
            AttachedFile { path, lines, tokens: estimate_tokens(&file.text), text: file.text, part_of: file.part_of }
        })
        .collect();
    let first = row.first_answer.unwrap_or_default();
    Ok(TestCase {
        id: filled(row.id).unwrap_or_else(|| Uuid::new_v4().to_string()),
        created_at: filled(row.saved_at).unwrap_or_else(|| at.to_rfc3339()),
        origin: normalize_origin(&row.task_written_by),
        task: row.task,
        context: filled(row.context),
        file_labels: files.iter().map(AttachedFile::label).collect(),
        files,
        model_id: first.model,
        reasoning: Reasoning::read(row.thinking_asked_for),
        answer: first.text,
        thinking: filled(first.thinking),
        thinking_level: filled(first.thinking_level),
        expected: filled(row.right_answer),
        for_training: row.use_for.as_deref() == Some("training"),
        runs: Vec::new(),
    })
}

/// What an import did.
#[derive(Debug, PartialEq, Serialize)]
pub struct Imported {
    pub added: usize,
    pub already_there: usize,
}

impl GlassCore {
    /// Takes in jobs from a file like the one `export_tests` writes: all of them or, if one can't
    /// be read, none. What models answered to them stays behind.
    pub async fn import_tests(&self, text: &str) -> Result<Imported> {
        let now = Utc::now();
        let lines = text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty());
        let cases: Vec<TestCase> = lines
            .map(|(n, line)| {
                serde_json::from_str::<Row>(line)
                    .map_err(anyhow::Error::from)
                    .and_then(|row| case_from_row(row, now + chrono::Duration::milliseconds(n as i64)))
                    .map_err(|err| anyhow!("Nothing was imported. Line {} of the file isn't a job: {err}.", n + 1))
            })
            .collect::<Result<_>>()?;
        if cases.is_empty() {
            bail!("There are no jobs in this file.");
        }
        let mut added = 0;
        for case in &cases {
            added += usize::from(self.db.add_test(case).await?);
        }
        self.events.publish(AppEvent::TestSetUpdated);
        Ok(Imported { added, already_there: cases.len() - added })
    }

    pub async fn save_test(&self, answer_id: &str) -> Result<()> {
        let chat_id = self.db.chat_of_message(answer_id).await?;
        let chat = match chat_id {
            Some(id) => self.db.get_chat_detail(&id).await?,
            None => None,
        };
        let chat = chat.context("That answer is no longer there.")?;
        if !self.db.add_test(&case_from(&chat, answer_id)?).await? {
            bail!("This job is in your test set already.");
        }
        self.events.publish(AppEvent::TestSetUpdated);
        Ok(())
    }

    /// Runs the test set, or one test of it, on a model: one job after the other, and none
    /// starts while the Mac is short of memory. Each job is a chat of its own until it ends. A
    /// model that can't be loaded ends the run: that says nothing about its answers. With `level`
    /// every job thinks that much, so that two models can be compared.
    pub async fn run_tests(
        self: &Arc<Self>,
        model_id: &str,
        only: Option<String>,
        level: Option<Reasoning>,
    ) -> Result<()> {
        let picked = self.resolve_model(Some(model_id), None).await?;
        if let Some(level) = level.filter(|level| !picked.model.offers(*level)) {
            bail!("{} can't be set to thinking “{}”.", picked.model.display_name, level.as_str());
        }
        let mut cases = self.db.list_tests().await?;
        cases.retain(|c| only.as_ref().map_or(!c.for_training, |id| *id == c.id));
        if cases.is_empty() {
            bail!("There is no test to run yet.");
        }
        let stop = CancellationToken::new();
        {
            let mut running = self.testing.lock().await;
            if running.as_ref().is_some_and(|t| !t.stop.is_cancelled()) {
                bail!("Your test set is already running.");
            }
            let progress = TestProgress {
                model_id: picked.model.id.clone(),
                at: 1,
                total: cases.len(),
                waits_for: None,
            };
            *running = Some(Testing { stop: stop.clone(), progress });
        }
        let core = Arc::clone(self);
        tokio::spawn(async move {
            // Also marks the end, so the next run may start
            let over = stop.clone().drop_guard();
            let mut unchanged = 0;
            // Oldest first, as they were saved
            for (n, case) in cases.iter().rev().enumerate() {
                match core.run_test(case, &picked, level, &stop, n + 1).await {
                    Ok(Ran::Saved) => {}
                    Ok(Ran::EarlierStays) => unchanged += 1,
                    Ok(Ran::Stopped) => break,
                    Err(err) => {
                        core.events.publish(AppEvent::lasting_notice(format!(
                            "The test stopped at {} of {}: {err}",
                            n + 1,
                            cases.len()
                        )));
                        break;
                    }
                }
            }
            if unchanged > 0 {
                core.events.publish(AppEvent::lasting_notice(format!(
                    "{unchanged} of {} tests failed this time, so {} keeps its earlier answers there.",
                    cases.len(),
                    picked.model.display_name
                )));
            }
            drop(over);
            core.events.publish(AppEvent::TestSetUpdated);
        });
        self.events.publish(AppEvent::TestSetUpdated);
        Ok(())
    }

    async fn show_progress(&self, stop: &CancellationToken, at: usize, waits_for: Option<&'static str>) {
        let changed = match self.testing.lock().await.as_mut() {
            // Not once it is stopped: another run may have begun
            Some(t) if !stop.is_cancelled() => {
                let next = TestProgress { at, waits_for, ..t.progress.clone() };
                std::mem::replace(&mut t.progress, next.clone()) != next
            }
            _ => false,
        };
        if changed {
            self.events.publish(AppEvent::TestSetUpdated);
        }
    }

    async fn run_test(
        self: &Arc<Self>,
        case: &TestCase,
        picked: &roles::Picked,
        level: Option<Reasoning>,
        stop: &CancellationToken,
        at: usize,
    ) -> Result<Ran> {
        while !stop.is_cancelled() {
            let waits_for = match self.runner.memory() {
                MemoryState::Enough if self.runner.has_room() => None,
                MemoryState::Enough => Some("slot"),
                _ => Some("memory"),
            };
            self.show_progress(stop, at, waits_for).await;
            if waits_for.is_none() {
                break;
            }
            tokio::select! {
                _ = stop.cancelled() => {}
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
        }
        if stop.is_cancelled() {
            return Ok(Ran::Stopped);
        }
        let delegated = is_delegated(&case.origin);
        // The level all models get, or what the task asked for, or what this model gets in daily use
        let reasoning = level.or(case.reasoning).or(picked.reasoning.filter(|_| delegated));
        let begun = Instant::now();
        let title: String = case.task.lines().next().unwrap_or_default().chars().take(40).collect();
        let (job, mut done) = self
            .start_chat_turn(StartTurnRequest {
                title: Some(format!("Test: {title}")),
                origin: "me".to_string(),
                model_id: picked.model.id.clone(),
                prompt: case.task.clone(),
                context: case.context.clone(),
                files: case.files.clone(),
                reasoning,
                as_delegated: delegated,
                ..Default::default()
            })
            .await?;
        self.db.set_ui_state(TEST_CHAT_KEY, &json!(job.chat.id)).await?;
        let out = tokio::select! {
            out = &mut done => out,
            _ = stop.cancelled() => {
                self.cancel_run_by(&job.job_id, CancelledBy::User).await;
                done.await
            }
        };
        self.delete_chat(&job.chat.id).await?;
        self.db.forget_ui_state(TEST_CHAT_KEY).await?;
        let out = out.context("the job ended without a result")?;
        if out.status == "cancelled" {
            return Ok(Ran::Stopped);
        }
        if let Some(err) = &out.error {
            // Without its model the other tests would fail too, whatever it knows
            if engine_is_gone(self.active_provider().await.as_ref(), &picked.model.id).await {
                bail!("{err}");
            }
        }
        let right = case.expected.as_deref().is_some_and(|e| same(e, &out.output_text));
        // Its own time, without loading and waiting
        let took = out.stats.as_ref().map_or(begun.elapsed().as_millis() as i64, |s| s.total_ms as i64);
        let saved = self
            .db
            .add_test_run(&TestRun {
                id: Uuid::new_v4().to_string(),
                case_id: case.id.clone(),
                created_at: String::new(),
                model_id: picked.model.id.clone(),
                // What it was given, which can be less than what was asked for
                reasoning: reasoning.and_then(|r| picked.model.closest(r)).map(|r| r.as_str().to_string()),
                answer: out.output_text.trim().to_string(),
                thinking: Some(out.thought_text.trim().to_string()).filter(|t| !t.is_empty()),
                thinking_level: self.active_provider().await.thinking_level(&picked.model.id, reasoning),
                error: out.error,
                total_ms: took,
                mark: right.then_some(Mark::Right),
                weights: picked.model.weights.clone(),
            })
            .await?;
        Ok(if saved { Ran::Saved } else { Ran::EarlierStays })
    }

    pub async fn stop_tests(&self) {
        if let Some(running) = self.testing.lock().await.as_ref() {
            running.stop.cancel();
        }
    }

    pub async fn tests_running(&self) -> Option<TestProgress> {
        let running = self.testing.lock().await;
        running.as_ref().filter(|t| !t.stop.is_cancelled()).map(|t| t.progress.clone())
    }

    /// Writes the whole test set to a new file in `folder`, one job per line. Task, files and
    /// answers stay apart, because not all of them may be used for the same things.
    pub async fn export_tests(&self, folder: &Path) -> Result<PathBuf> {
        let cases = self.db.list_tests().await?;
        if cases.is_empty() {
            bail!("There is no test to export yet.");
        }
        let mut lines = String::new();
        for case in cases.iter().rev() {
            let files: Vec<Value> = case
                .files
                .iter()
                .map(|f| match &f.part_of {
                    Some(part) => json!({ "name": f.label(), "text": f.text, "part_of": part }),
                    None => json!({ "name": f.label(), "text": f.text }),
                })
                .collect();
            let runs: Vec<Value> = case
                .runs
                .iter()
                .map(|run| {
                    let mut row = json!(run);
                    row["thinking"] = json!(run.thinking);
                    row["thinking_level"] = json!(run.thinking_level);
                    row
                })
                .collect();
            let row = json!({
                "id": case.id,
                "saved_at": case.created_at,
                "task_written_by": case.origin,
                "task": case.task,
                "context": case.context,
                "files": files,
                "thinking_asked_for": case.reasoning,
                "first_answer": { "model": case.model_id, "text": case.answer,
                    "thinking": case.thinking, "thinking_level": case.thinking_level },
                "right_answer": case.expected,
                "use_for": if case.for_training { "training" } else { "comparing" },
                "runs": runs,
            });
            lines.push_str(&row.to_string());
            lines.push('\n');
        }
        let day = chrono::Local::now().format("%Y-%m-%d");
        for n in 1..1000 {
            let more = if n == 1 { String::new() } else { format!("-{n}") };
            let path = folder.join(format!("glassroom-test-set-{day}{more}.jsonl"));
            // Never over another file
            match std::fs::File::create_new(&path) {
                Ok(mut file) => {
                    std::io::Write::write_all(&mut file, lines.as_bytes())?;
                    return Ok(path);
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(anyhow!("Can't write to {}: {err}", folder.display())),
            }
        }
        bail!("There are too many exports from today in {}.", folder.display())
    }
}
