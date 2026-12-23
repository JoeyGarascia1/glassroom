//! Who may run now and who waits.
//!
//! The person's own chats start at once or are refused. Agents' jobs may use every slot but one, so
//! a slot is left for the person, and wait in line when theirs are taken. They also wait while the
//! Mac is short of memory, because every job that runs beside another one needs more of it.
use super::awake::KeepAwake;
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::oneshot;

/// Jobs that may wait. An agent that sends more than this has most likely lost track.
pub const MAX_QUEUED_JOBS: usize = 32;

/// What macOS says about its memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryState {
    #[default]
    Enough,
    /// Agents' jobs run one at a time, so a Mac that stays like this still gets them done
    Tight,
    /// No agent's job starts
    Critical,
}

impl MemoryState {
    /// From `MemorySnapshot::pressure_level`.
    pub fn from_level(level: &str) -> Self {
        match level {
            "critical" => Self::Critical,
            "warn" => Self::Tight,
            _ => Self::Enough,
        }
    }
}

pub struct Admission {
    state: Mutex<State>,
}

struct State {
    max: usize,
    running: usize,
    /// How many of `running` belong to agents
    agents: usize,
    /// Chats with a run that is waiting, loading or answering
    chats: HashSet<String>,
    waiting: VecDeque<Waiter>,
    next_ticket: u64,
    awake: KeepAwake,
    memory: MemoryState,
}

struct Waiter {
    ticket: u64,
    grant: oneshot::Sender<Slot>,
}

impl State {
    fn agent_share(&self) -> usize {
        (self.max - 1).max(1)
    }

    /// Jobs of agents that could start now.
    fn free_for_agents(&self) -> usize {
        let free = (self.agent_share().saturating_sub(self.agents))
            .min(self.max.saturating_sub(self.running));
        match self.memory {
            MemoryState::Enough => free,
            MemoryState::Tight if self.running == 0 => free.min(1),
            MemoryState::Tight | MemoryState::Critical => 0,
        }
    }

    fn agent_may_start(&self) -> bool {
        self.free_for_agents() > 0
    }

    fn take_slot(&mut self, agent: bool) {
        self.running += 1;
        self.agents += usize::from(agent);
        self.awake.set(true);
    }

    fn free_slot(&mut self, agent: bool) {
        self.running -= 1;
        self.agents -= usize::from(agent);
        self.awake.set(self.running > 0);
    }
}

/// One parallel run. Dropping it starts the next job in line.
struct Slot {
    admission: Arc<Admission>,
    agent: bool,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.admission.lock().free_slot(self.agent);
        self.admission.start_waiting();
    }
}

/// A place in line. Dropping it gives the place up.
struct Ticket {
    admission: Arc<Admission>,
    id: u64,
    granted: oneshot::Receiver<Slot>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.admission.lock().waiting.retain(|w| w.ticket != self.id);
    }
}

struct ChatHold {
    admission: Arc<Admission>,
    chat_id: String,
}

impl Drop for ChatHold {
    fn drop(&mut self) {
        self.admission.lock().chats.remove(&self.chat_id);
    }
}

/// Held for a whole turn, from admission until its last write: a slot or a place in line, and the
/// chat, which can only have one run at a time.
pub struct Permit {
    admission: Arc<Admission>,
    slot: Option<Slot>,
    ticket: Option<Ticket>,
    chat: Option<ChatHold>,
}

impl Permit {
    /// Reserves the chat that was created for this turn.
    pub fn bind_chat(&mut self, chat_id: &str) {
        if self.chat.is_none() {
            self.admission.lock().chats.insert(chat_id.to_string());
            self.chat = Some(ChatHold {
                admission: Arc::clone(&self.admission),
                chat_id: chat_id.to_string(),
            });
        }
    }

    /// Set while the job waits for a slot.
    pub fn ticket(&self) -> Option<u64> {
        self.ticket.as_ref().map(|t| t.id)
    }

    /// Returns once the job has a slot.
    pub async fn ready(&mut self) {
        if let Some(ticket) = self.ticket.as_mut() {
            self.slot = (&mut ticket.granted).await.ok();
            self.ticket = None;
        }
    }
}

impl Admission {
    pub fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                max: max.max(1),
                running: 0,
                agents: 0,
                chats: HashSet::new(),
                waiting: VecDeque::new(),
                next_ticket: 0,
                awake: KeepAwake::default(),
                memory: MemoryState::default(),
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_max(self: &Arc<Self>, max: usize) {
        self.lock().max = max.max(1);
        self.start_waiting();
    }

    /// Holds agents' jobs back, or lets them go on.
    pub fn set_memory(self: &Arc<Self>, memory: MemoryState) {
        let before = std::mem::replace(&mut self.lock().memory, memory);
        if before != memory {
            tracing::info!("Memory for agents' jobs: {memory:?}, was {before:?}");
            self.start_waiting();
        }
    }

    pub fn memory(&self) -> MemoryState {
        self.lock().memory
    }

    /// Whether a chat of the user's own could start now.
    pub fn has_room(&self) -> bool {
        let s = self.lock();
        s.running < s.max
    }

    /// Reserves a slot and the chat before any model is loaded or unloaded. An agent's job gets a
    /// place in line instead when no slot is free; the person's chat is refused.
    pub fn admit(self: &Arc<Self>, chat_id: Option<&str>, agent: bool) -> Result<Permit> {
        let mut s = self.lock();
        if chat_id.is_some_and(|id| s.chats.contains(id)) {
            return Err(anyhow!(
                "This chat is already running or waiting. Wait for it to finish or click Stop first."
            ));
        }
        let start = if agent {
            s.waiting.is_empty() && s.agent_may_start()
        } else {
            s.running < s.max
        };
        let (mut slot, mut ticket) = (None, None);
        if start {
            s.take_slot(agent);
            slot = Some(Slot {
                admission: Arc::clone(self),
                agent,
            });
        } else if !agent {
            return Err(anyhow!(
                "Not sent: {}, which is your limit. Try again when one is done, or raise “Chats running at once” in Settings.",
                if s.max == 1 { "1 chat is running".to_string() } else { format!("{} chats are running", s.max) }
            ));
        } else if s.waiting.len() >= MAX_QUEUED_JOBS {
            return Err(anyhow!(
                "Not started: {MAX_QUEUED_JOBS} jobs are already waiting. Wait for some to finish."
            ));
        } else {
            let (grant, granted) = oneshot::channel();
            let id = s.next_ticket;
            s.next_ticket += 1;
            s.waiting.push_back(Waiter { ticket: id, grant });
            ticket = Some(Ticket {
                admission: Arc::clone(self),
                id,
                granted,
            });
        }
        let chat = chat_id.map(|id| {
            s.chats.insert(id.to_string());
            ChatHold {
                admission: Arc::clone(self),
                chat_id: id.to_string(),
            }
        });
        Ok(Permit {
            admission: Arc::clone(self),
            slot,
            ticket,
            chat,
        })
    }

    /// Hands free slots to the jobs at the front of the line.
    fn start_waiting(self: &Arc<Self>) {
        loop {
            let next = {
                let mut s = self.lock();
                if !s.agent_may_start() {
                    return;
                }
                let Some(next) = s.waiting.pop_front() else {
                    return;
                };
                s.take_slot(true);
                next
            };
            // If the job was stopped just now, the slot comes back and goes to the next one
            let _ = next.grant.send(Slot {
                admission: Arc::clone(self),
                agent: true,
            });
        }
    }

    /// The place in line, counting from 1.
    pub fn position(&self, ticket: u64) -> Option<usize> {
        let s = self.lock();
        s.waiting
            .iter()
            .position(|w| w.ticket == ticket)
            .map(|at| at + 1)
    }

    /// For agents: how many jobs they may run at once, and how many would start right away.
    pub fn agent_slots(&self) -> (usize, usize) {
        let s = self.lock();
        let free = if s.waiting.is_empty() { s.free_for_agents() } else { 0 };
        (s.agent_share(), free)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_slot_stays_free_for_the_person_and_jobs_start_in_order() {
        let a = Admission::new(3);
        let first = a.admit(None, true).unwrap();
        let _second = a.admit(None, true).unwrap();
        let mut third = a.admit(None, true).unwrap();
        let mut fourth = a.admit(None, true).unwrap();
        assert_eq!(a.agent_slots(), (2, 0));
        assert_eq!(a.position(third.ticket().unwrap()), Some(1));
        assert_eq!(a.position(fourth.ticket().unwrap()), Some(2));

        // The person still gets in, and only then is it full
        let mine = a.admit(Some("mine"), false).unwrap();
        assert!(a.admit(None, false).is_err());
        assert!(a.admit(Some("mine"), true).is_err());

        drop(first);
        third.ready().await;
        assert!(third.ticket().is_none() && fourth.ticket().is_some());
        drop(mine);
        assert!(fourth.ticket().is_some(), "agents may not take the last slot");
        a.set_max(4);
        fourth.ready().await;
        assert!(a.admit(Some("mine"), false).is_ok());
    }

    #[tokio::test]
    async fn agents_wait_while_memory_is_short_and_the_person_doesnt() {
        let a = Admission::new(4);
        let first = a.admit(None, true).unwrap();
        // The names macOS's levels have in `MemorySnapshot`
        a.set_memory(MemoryState::from_level("warn"));
        assert_eq!(a.memory(), MemoryState::Tight);
        let mut second = a.admit(None, true).unwrap();
        let mut third = a.admit(None, true).unwrap();
        assert!(second.ticket().is_some() && third.ticket().is_some());
        assert_eq!(a.agent_slots(), (3, 0));
        let mine = a.admit(None, false).unwrap();
        assert!(mine.ticket().is_none());

        // One at a time, and not beside the person's chat either
        drop(first);
        assert!(second.ticket().is_some());
        drop(mine);
        second.ready().await;
        assert!(third.ticket().is_some());

        a.set_memory(MemoryState::from_level("critical"));
        drop(second);
        assert_eq!(a.position(third.ticket().unwrap()), Some(1), "nothing starts now");
        assert!(a.admit(None, false).unwrap().ticket().is_none());

        a.set_memory(MemoryState::from_level("nominal"));
        third.ready().await;
        assert_eq!(a.agent_slots(), (3, 2));
        drop(third);
        a.set_memory(MemoryState::Tight);
        assert_eq!(a.agent_slots(), (3, 1), "a single job may still start");
    }

    #[tokio::test]
    async fn a_stopped_job_gives_up_its_place() {
        let a = Admission::new(1);
        let running = a.admit(None, true).unwrap();
        let stopped = a.admit(Some("c"), true).unwrap();
        let mut next = a.admit(None, true).unwrap();
        drop(stopped);
        assert_eq!(a.position(next.ticket().unwrap()), Some(1));
        drop(running);
        // A slot granted to a job that is stopped before it notices goes to the next one
        let granted = next;
        let mut last = a.admit(None, true).unwrap();
        drop(granted);
        last.ready().await;
        assert_eq!(a.agent_slots(), (1, 0));
        drop(last);
        assert_eq!(a.agent_slots(), (1, 1));
        next = a.admit(Some("c"), true).unwrap();
        assert!(next.ticket().is_none());
    }

    #[test]
    fn the_mac_stays_awake_while_a_slot_is_in_use() {
        let a = Admission::new(2);
        let helper = || a.lock().awake.process();
        assert_eq!(helper(), None);
        let first = a.admit(None, false).unwrap();
        let running = helper().expect("caffeinate runs");
        let second = a.admit(None, false).unwrap();
        drop(first);
        assert_eq!(helper(), Some(running), "one process for all jobs");
        drop(second);
        assert_eq!(helper(), None);
        // Signal 0 only asks whether the process is still there
        assert_ne!(unsafe { libc::kill(running as i32, 0) }, 0);
    }

    #[test]
    fn the_line_has_an_end() {
        let a = Admission::new(1);
        let held: Vec<Permit> = (0..=MAX_QUEUED_JOBS)
            .map(|_| a.admit(None, true).unwrap())
            .collect();
        assert!(a.admit(None, true).is_err());
        drop(held);
        assert_eq!(a.agent_slots(), (1, 1));
    }
}
