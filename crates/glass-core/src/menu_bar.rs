//! What the menu bar icon shows: the jobs that run now, and what happened since the user last
//! looked at the window.
use crate::db::ChatRecord;
use crate::events::{AppEvent, DownloadStatus, EngineHealth};
use crate::runner::is_delegated;
use chrono::{DateTime, Local};
use std::collections::BTreeSet;

const TITLE_CHARS: usize = 44;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Problem {
    OwnChat,
    Engine,
    Bridge,
    Download,
}

impl Problem {
    fn text(self) -> &'static str {
        match self {
            // Named among the chats that ended
            Self::OwnChat => "",
            Self::Engine => "LM Studio can't be reached",
            Self::Bridge => "Agents can't connect: the MCP bridge is down",
            Self::Download => "A download failed",
        }
    }
}

struct Run {
    chat_id: String,
    title: String,
    waiting: bool,
    since: DateTime<Local>,
}

/// A chat of the user's own that ended while they weren't looking
struct Ended {
    chat_id: String,
    title: String,
    failed: bool,
}

/// So many at most; the chat list has them all
const MAX_ENDED: usize = 5;

#[derive(Default)]
pub struct MenuBar {
    runs: Vec<Run>,
    /// The latest one first
    ended: Vec<Ended>,
    /// Agents' jobs. The agent is told, so for the user a number will do
    finished: u32,
    failed: u32,
    /// What the user hasn't seen yet
    problems: BTreeSet<Problem>,
    engine_offline: bool,
    bridge_down: bool,
    /// Loaded models: (model_id, display_name, rounded GB)
    loaded_models: Vec<(String, String, u32)>,
    /// Whole GB free for local models
    free_gb: Option<u32>,
}

/// Compared with the last one, so the menu is only rebuilt when it reads differently.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuBarView {
    /// Next to the icon: how many jobs are running
    pub count: Option<String>,
    pub needs_you: bool,
    /// Chat ID and text of every job
    pub runs: Vec<(String, String)>,
    /// The same for the user's own chats that ended
    pub ended: Vec<(String, String)>,
    pub news: Vec<String>,
    /// Calm 1-line summary of loaded models & RAM headroom (e.g. "2 models · 61 GB free")
    pub memory_summary: Option<String>,
    /// Loaded model IDs and labels for 1-click unload from the menu bar
    pub unloadable_models: Vec<(String, String)>,
}

fn is_busy(status: &str) -> bool {
    matches!(status, "queued" | "loading" | "thinking" | "tool_running" | "streaming")
}

impl MenuBar {
    /// `looking` is whether the window is in front, where the user sees all of this anyway.
    pub fn apply(&mut self, event: &AppEvent, looking: bool) {
        match event {
            AppEvent::ChatUpdated(chat) => self.chat_changed(chat, looking),
            AppEvent::ChatDeleted { chat_id } => {
                self.runs.retain(|r| r.chat_id != *chat_id);
                self.forget_ended(chat_id);
            }
            AppEvent::EngineHealthChanged { health, .. } => {
                let offline = *health == EngineHealth::Offline;
                self.set(Problem::Engine, offline, self.engine_offline, looking);
                self.engine_offline = offline;
            }
            AppEvent::McpStatusChanged { error, .. } => {
                let down = error.is_some();
                self.set(Problem::Bridge, down, self.bridge_down, looking);
                self.bridge_down = down;
            }
            AppEvent::DownloadProgress { status: DownloadStatus::Failed, .. } if !looking => {
                self.problems.insert(Problem::Download);
            }
            AppEvent::ModelsUpdated(models) => {
                self.loaded_models = models
                    .iter()
                    .filter(|m| m.state == crate::provider::ModelState::Loaded)
                    .map(|m| {
                        (
                            m.id.clone(),
                            m.display_name.clone(),
                            m.loaded_vram_gb.max(m.size_gb).round() as u32,
                        )
                    })
                    .collect();
            }
            AppEvent::MemoryUpdated(snap) => {
                let free = snap.free_for_models_gb.max(0.0);
                // Half a GB up and down is no news, and every change rebuilds the menu
                if !self.free_gb.is_some_and(|shown| (free - f64::from(shown)).abs() < 0.8) {
                    self.free_gb = Some(free.round() as u32);
                }
            }
            _ => {}
        }
    }

    /// A state that is still bad after the user saw it doesn't ask for attention again.
    fn set(&mut self, problem: Problem, bad: bool, was_bad: bool, looking: bool) {
        if !bad {
            self.problems.remove(&problem);
        } else if !was_bad && !looking {
            self.problems.insert(problem);
        }
    }

    fn chat_changed(&mut self, chat: &ChatRecord, looking: bool) {
        let known = self.runs.iter().position(|r| r.chat_id == chat.id);
        if is_busy(&chat.status) {
            self.forget_ended(&chat.id);
            let waiting = chat.status == "queued";
            match known {
                Some(at) => {
                    let run = &mut self.runs[at];
                    if run.waiting && !waiting {
                        run.since = Local::now();
                    }
                    run.waiting = waiting;
                    run.title.clone_from(&chat.title);
                }
                None => self.runs.push(Run {
                    chat_id: chat.id.clone(),
                    title: chat.title.clone(),
                    waiting,
                    since: Local::now(),
                }),
            }
            return;
        }
        // Renaming or moving a chat also sends its last status, which is no news
        let Some(at) = known else {
            if let Some(ended) = self.ended.iter_mut().find(|e| e.chat_id == chat.id) {
                ended.title.clone_from(&chat.title);
            }
            return;
        };
        self.runs.remove(at);
        if looking {
            return;
        }
        let failed = match chat.status.as_str() {
            "completed" => false,
            "failed" => true,
            // Whoever stopped it knows
            _ => return,
        };
        if is_delegated(&chat.origin) {
            *if failed { &mut self.failed } else { &mut self.finished } += 1;
            return;
        }
        let ended = Ended { chat_id: chat.id.clone(), title: chat.title.clone(), failed };
        self.ended.insert(0, ended);
        self.ended.truncate(MAX_ENDED);
        if failed {
            self.problems.insert(Problem::OwnChat);
        }
    }

    fn forget_ended(&mut self, chat_id: &str) {
        self.ended.retain(|e| e.chat_id != chat_id);
        if !self.ended.iter().any(|e| e.failed) {
            self.problems.remove(&Problem::OwnChat);
        }
    }

    /// The user brought the window to the front.
    pub fn looked(&mut self) {
        self.problems.clear();
        self.ended.clear();
        (self.finished, self.failed) = (0, 0);
    }

    /// Drops jobs that ended unnoticed, after events were missed.
    pub fn keep_running(&mut self, chat_ids: &[String]) {
        self.runs.retain(|r| chat_ids.contains(&r.chat_id));
    }

    pub fn view(&self) -> MenuBarView {
        let running = self.runs.iter().filter(|r| !r.waiting).count();
        let texts = self.problems.iter().map(|p| p.text()).filter(|text| !text.is_empty());
        let mut news: Vec<String> = texts.map(str::to_string).collect();
        let ended: Vec<String> = [(self.finished, "finished"), (self.failed, "failed")]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        if !ended.is_empty() {
            news.push(format!("Agents' jobs since you last looked: {}", ended.join(", ")));
        }
        let memory_summary = match (self.loaded_models.len(), self.free_gb) {
            (0, Some(free)) => Some(format!("No models loaded · {free} GB free")),
            (1, Some(free)) => Some(format!("1 model loaded · {free} GB free")),
            (n, Some(free)) => Some(format!("{n} models loaded · {free} GB free")),
            (1, None) => Some("1 model loaded".to_string()),
            (n, None) if n > 1 => Some(format!("{n} models loaded")),
            _ => None,
        };
        let unloadable_models = self
            .loaded_models
            .iter()
            .map(|(id, name, gb)| (id.clone(), format!("Unload {name} ({gb} GB)")))
            .collect();
        MenuBarView {
            count: (running > 0).then(|| running.to_string()),
            needs_you: !self.problems.is_empty(),
            runs: self.runs.iter().map(|r| (r.chat_id.clone(), r.line())).collect(),
            ended: self.ended.iter().map(|e| (e.chat_id.clone(), e.line())).collect(),
            news,
            memory_summary,
            unloadable_models,
        }
    }
}

fn shortened(title: &str) -> String {
    let mut short: String = title.chars().take(TITLE_CHARS).collect();
    if title.chars().count() > TITLE_CHARS {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    short
}

impl Ended {
    fn line(&self) -> String {
        let how = if self.failed { "failed" } else { "answered" };
        format!("{}: {how}", shortened(&self.title))
    }
}

impl Run {
    fn line(&self) -> String {
        let title = shortened(&self.title);
        if self.waiting {
            format!("{title}: waiting")
        } else {
            format!("{title}: since {}", self.since.format("%H:%M"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProviderMode;

    fn chat(id: &str, origin: &str, status: &str) -> AppEvent {
        AppEvent::ChatUpdated(ChatRecord {
            id: id.to_string(),
            title: format!("Chat {id}"),
            origin: origin.to_string(),
            sender_label: None,
            folder_id: None,
            model_id: "m".to_string(),
            lm_response_id: None,
            status: status.to_string(),
            created_at: String::new(),
            updated_at: String::new(),
        })
    }

    fn engine(health: EngineHealth) -> AppEvent {
        AppEvent::EngineHealthChanged {
            health,
            provider_mode: ProviderMode::Live,
            detail: String::new(),
        }
    }

    #[test]
    fn it_counts_running_jobs_and_lists_waiting_ones() {
        let mut bar = MenuBar::default();
        assert_eq!(bar.view(), MenuBarView::default());
        for (id, status) in [("a", "loading"), ("b", "queued"), ("a", "streaming")] {
            bar.apply(&chat(id, "claude", status), false);
        }
        let view = bar.view();
        assert_eq!(view.count.as_deref(), Some("1"));
        assert_eq!(view.runs.len(), 2);
        assert!(view.runs[0].1.starts_with("Chat a: since "));
        assert_eq!(view.runs[1].1, "Chat b: waiting");
        assert!(!view.needs_you && view.news.is_empty());

        // A renamed chat goes by its new name
        if let AppEvent::ChatUpdated(mut renamed) = chat("b", "claude", "queued") {
            renamed.title = "Budget".to_string();
            bar.apply(&AppEvent::ChatUpdated(renamed), false);
        }
        assert_eq!(bar.view().runs[1].1, "Budget: waiting");
    }

    #[test]
    fn an_agents_failure_is_news_and_your_own_needs_you() {
        let mut bar = MenuBar::default();
        for (id, origin, end) in [("a", "claude", "completed"), ("b", "claude", "failed")] {
            bar.apply(&chat(id, origin, "loading"), false);
            bar.apply(&chat(id, origin, end), false);
        }
        let view = bar.view();
        assert_eq!(view.news, ["Agents' jobs since you last looked: 1 finished, 1 failed"]);
        assert!(!view.needs_you && view.count.is_none());

        bar.apply(&chat("c", "me", "loading"), false);
        bar.apply(&chat("c", "me", "failed"), false);
        assert!(bar.view().needs_you);
        bar.looked();
        assert_eq!(bar.view(), MenuBarView::default());
    }

    #[test]
    fn your_own_chats_are_named_until_you_look_or_ask_again() {
        let mut bar = MenuBar::default();
        let run = |bar: &mut MenuBar, id: &str, end: &str| {
            bar.apply(&chat(id, "me", "loading"), false);
            bar.apply(&chat(id, "me", end), false);
        };
        run(&mut bar, "a", "completed");
        run(&mut bar, "b", "failed");
        run(&mut bar, "c", "cancelled");
        let view = bar.view();
        let lines: Vec<&str> = view.ended.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(lines, ["Chat b: failed", "Chat a: answered"]);
        assert!(view.needs_you, "only the failure asks for the dot");

        // Asked again: neither the old end nor its dot is true any more
        bar.apply(&chat("b", "me", "loading"), false);
        assert!(!bar.view().needs_you);
        assert_eq!(bar.view().ended.len(), 1);
        bar.apply(&AppEvent::ChatDeleted { chat_id: "a".to_string() }, false);
        assert!(bar.view().ended.is_empty());
        for id in ["1", "2", "3", "4", "5", "6"] {
            run(&mut bar, id, "completed");
        }
        assert_eq!(bar.view().ended.len(), MAX_ENDED);
        assert_eq!(bar.view().ended[0].1, "Chat 6: answered");
    }

    #[test]
    fn what_happens_while_you_look_is_not_news() {
        let mut bar = MenuBar::default();
        bar.apply(&chat("a", "me", "loading"), true);
        bar.apply(&chat("a", "me", "failed"), true);
        bar.apply(&engine(EngineHealth::Offline), true);
        // Moving a finished chat to a folder sends its status again
        bar.apply(&chat("a", "me", "failed"), false);
        assert_eq!(bar.view(), MenuBarView::default());
        // Still offline: nothing new
        bar.apply(&engine(EngineHealth::Offline), false);
        assert!(!bar.view().needs_you);
    }

    #[test]
    fn a_problem_goes_away_when_it_is_solved() {
        let mut bar = MenuBar::default();
        bar.apply(&engine(EngineHealth::Offline), false);
        assert!(bar.view().needs_you);
        bar.apply(&engine(EngineHealth::Healthy), false);
        assert_eq!(bar.view(), MenuBarView::default());
    }

    #[test]
    fn missed_events_leave_no_ghosts() {
        let mut bar = MenuBar::default();
        bar.apply(&chat("a", "claude", "streaming"), false);
        bar.apply(&chat("b", "claude", "streaming"), false);
        bar.keep_running(&["b".to_string()]);
        assert_eq!(bar.view().count.as_deref(), Some("1"));
    }
}
