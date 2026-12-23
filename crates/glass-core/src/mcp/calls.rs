//! The last call an agent made and the last one that was refused, for the user: "Claude doesn't use
//! it" has different answers depending on whether it ever called. Kept until GLASSROOM is closed,
//! never logged.
use crate::GlassCore;
use crate::events::AppEvent;
use crate::files::{self, NotRead};
use chrono::Utc;
use rmcp::model::Implementation;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentCalls {
    pub last_call: Option<AgentCall>,
    pub last_refusal: Option<Refusal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentCall {
    /// The app that called, by the name it gives itself
    pub who: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refusal {
    pub who: String,
    pub at: String,
    pub why: String,
    /// Sharing this folder would let the same call through
    pub folder: Option<String>,
}

/// Text from an agent, short enough and safe to show in one line.
fn tidy(text: &str, most: usize) -> String {
    let one_line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut short: String = one_line.trim().chars().take(most).collect();
    if short.chars().count() == most {
        short.push('…');
    }
    short
}

fn name_of(client: Option<&Implementation>) -> String {
    let name = client.map(|c| c.title.as_deref().unwrap_or(&c.name).trim()).unwrap_or_default();
    match name {
        "" => "An agent".to_string(),
        "claude-code" => "Claude Code".to_string(),
        name if name.starts_with("local-agent-mode") => "Claude's desktop chat".to_string(),
        name => tidy(name, 60),
    }
}

impl GlassCore {
    pub fn agent_calls(&self) -> AgentCalls {
        self.agent_calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn change_agent_calls(&self, change: impl FnOnce(&mut AgentCalls)) {
        let calls = {
            let mut calls = self.agent_calls.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut calls);
            calls.clone()
        };
        self.events.publish(AppEvent::AgentCalled(calls));
    }

    pub(super) fn note_call(&self, client: Option<&Implementation>) {
        let call = AgentCall { who: name_of(client), at: Utc::now().to_rfc3339() };
        self.change_agent_calls(|calls| calls.last_call = Some(call));
    }

    pub(super) fn note_refusal(&self, client: Option<&Implementation>, err: &anyhow::Error) {
        let outside = err.downcast_ref::<NotRead>().and_then(|e| e.outside.as_deref());
        let refusal = Refusal {
            who: name_of(client),
            at: Utc::now().to_rfc3339(),
            why: match outside {
                Some(path) => format!("{} isn't in a shared folder.", tidy(path, 300)),
                None => tidy(&err.to_string(), 300),
            },
            folder: outside
                .and_then(files::folder_to_share)
                .map(|folder| folder.display().to_string()),
        };
        self.change_agent_calls(|calls| calls.last_refusal = Some(refusal));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_agent_sends_stays_one_short_line() {
        let named = |name: &str| name_of(Some(&Implementation::new(name, "1")));
        assert_eq!(named("claude-code"), "Claude Code");
        assert_eq!(named("local-agent-mode-glassroom"), "Claude's desktop chat");
        assert_eq!(named("a\nb"), "a b");
        assert_eq!(named(&"x".repeat(500)).chars().count(), 61);
        assert_eq!(name_of(None), "An agent");
    }
}
