//! Sends events to the window in batches. Text arrives token by token; the window redraws once per
//! batch, so the pace decides how much work a running answer costs.
use crate::events::AppEvent;
use crate::provider::StreamBlock;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// 30 times a second, every fourth picture of a 120 Hz screen: text flows without judder.
pub const SHOWN_PACE: Duration = Duration::from_millis(33);
/// The user works in another app beside it. Text still moves, for two thirds of the work.
pub const BESIDE_PACE: Duration = Duration::from_millis(100);
/// Nobody watches, but the window has to be right when the user comes back.
pub const HIDDEN_PACE: Duration = Duration::from_millis(500);
/// Events that belong together arrive within this time.
const GATHER: Duration = Duration::from_millis(8);
const MAX_BATCH: usize = 64;

/// Runs until `cancel`, or until `send` returns false because the window is gone. When `shown`
/// turns true or the window comes to the front, everything held back is sent at once.
pub async fn forward_events(
    mut events: Receiver<AppEvent>,
    mut shown: watch::Receiver<bool>,
    mut in_front: watch::Receiver<bool>,
    cancel: CancellationToken,
    mut send: impl FnMut(Vec<AppEvent>) -> bool,
) {
    let mut last_sent: Option<Instant> = None;
    loop {
        let first = tokio::select! {
            _ = cancel.cancelled() => return,
            next = events.recv() => next,
        };
        let mut batch = Batch::default();
        let mut open = batch.take(first);
        let gathered = Instant::now() + GATHER;
        while open && batch.events.len() < MAX_BATCH {
            let pace = match (*shown.borrow_and_update(), *in_front.borrow_and_update()) {
                (false, _) => HIDDEN_PACE,
                (true, false) => BESIDE_PACE,
                (true, true) => SHOWN_PACE,
            };
            let due = last_sent.map_or(gathered, |at| gathered.max(at + pace));
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep_until(due) => break,
                Ok(()) = shown.changed() => {}
                Ok(()) = in_front.changed() => {}
                next = events.recv() => open = batch.take(next),
            }
        }
        last_sent = Some(Instant::now());
        if !batch.events.is_empty() && !send(batch.events) || !open {
            return;
        }
    }
}

#[derive(Default)]
struct Batch {
    events: Vec<AppEvent>,
    /// Where text of the same message and kind can still be added
    open_text: HashMap<(String, String, bool), usize>,
}

impl Batch {
    /// False when no more events can come.
    fn take(&mut self, next: Result<AppEvent, RecvError>) -> bool {
        match next {
            Ok(event) => self.push(event),
            Err(RecvError::Lagged(skipped)) => self.events.push(AppEvent::ResyncRequired {
                reason: format!("The window missed {skipped} events"),
            }),
            Err(RecvError::Closed) => return false,
        }
        true
    }

    /// Joins text of the same message, also when two chats stream at once.
    fn push(&mut self, event: AppEvent) {
        if let AppEvent::StreamBlockReceived { chat_id, message_id, block } = &event {
            let key = |thought| (chat_id.clone(), message_id.clone(), thought);
            let (thought, text) = match block {
                StreamBlock::ThoughtDelta(text) => (true, text),
                StreamBlock::TextDelta(text) => (false, text),
                _ => {
                    // Anything else ends the paragraph, so the order of the blocks stays right
                    self.open_text.remove(&key(true));
                    self.open_text.remove(&key(false));
                    self.events.push(event);
                    return;
                }
            };
            if let Some(&at) = self.open_text.get(&key(thought)) {
                if let AppEvent::StreamBlockReceived {
                    block: StreamBlock::ThoughtDelta(so_far) | StreamBlock::TextDelta(so_far),
                    ..
                } = &mut self.events[at]
                {
                    so_far.push_str(text);
                    return;
                }
            }
            self.open_text.insert(key(thought), self.events.len());
            // Reasoning and answer never grow side by side
            self.open_text.remove(&key(!thought));
        }
        self.events.push(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use tokio::sync::mpsc;

    fn text(chat: &str, block: StreamBlock) -> AppEvent {
        AppEvent::StreamBlockReceived {
            chat_id: chat.to_string(),
            message_id: format!("{chat}-answer"),
            block,
        }
    }

    fn read(batch: &[AppEvent]) -> Vec<String> {
        batch
            .iter()
            .map(|e| match e {
                AppEvent::StreamBlockReceived { chat_id, block, .. } => match block {
                    StreamBlock::TextDelta(t) => format!("{chat_id}:{t}"),
                    StreamBlock::ThoughtDelta(t) => format!("{chat_id}?{t}"),
                    _ => format!("{chat_id}!"),
                },
                AppEvent::ResyncRequired { .. } => "resync".to_string(),
                _ => "other".to_string(),
            })
            .collect()
    }

    struct Setup {
        bus: EventBus,
        shown: watch::Sender<bool>,
        in_front: watch::Sender<bool>,
        cancel: CancellationToken,
        batches: mpsc::UnboundedReceiver<(Duration, Vec<String>)>,
    }

    fn start(shown: bool, in_front: bool) -> Setup {
        let bus = EventBus::new(256);
        let (shown, seen) = watch::channel(shown);
        let (in_front, front) = watch::channel(in_front);
        let cancel = CancellationToken::new();
        let (tx, batches) = mpsc::unbounded_channel();
        let began = Instant::now();
        tokio::spawn(forward_events(bus.subscribe(), seen, front, cancel.clone(), move |batch| {
            tx.send((began.elapsed(), read(&batch))).is_ok()
        }));
        Setup { bus, shown, in_front, cancel, batches }
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_event_is_quick_and_the_rest_follow_the_pace() {
        for (shown, in_front, pace) in
            [(true, true, SHOWN_PACE), (true, false, BESIDE_PACE), (false, false, HIDDEN_PACE)]
        {
            let mut s = start(shown, in_front);
            for n in 0..200 {
                s.bus.publish(text("a", StreamBlock::TextDelta(format!("{n},"))));
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(HIDDEN_PACE).await;
            let mut all = Vec::new();
            while let Ok(batch) = s.batches.try_recv() {
                all.push(batch);
            }
            assert!(all[0].0 <= Duration::from_millis(10), "first after {:?}", all[0].0);
            for pair in all.windows(2) {
                assert!(pair[1].0 - pair[0].0 >= pace, "{:?} then {:?}", pair[0].0, pair[1].0);
            }
            let expected = 2000 / pace.as_millis() as usize;
            assert!(all.len().abs_diff(expected) <= 2, "{} batches", all.len());
            let whole: String = all.iter().flat_map(|(_, b)| b).map(|t| &t[2..]).collect();
            assert_eq!(whole, (0..200).map(|n| format!("{n},")).collect::<String>());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn coming_back_to_the_window_sends_what_was_held() {
        let mut s = start(false, false);
        s.bus.publish(text("a", StreamBlock::TextDelta("one ".into())));
        s.batches.recv().await.unwrap();
        s.bus.publish(text("a", StreamBlock::TextDelta("two".into())));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(s.batches.try_recv().is_err(), "nothing is sent while hidden");
        s.shown.send(true).unwrap();
        tokio::time::sleep(Duration::from_millis(1)).await;
        s.batches.try_recv().expect_err("beside another app, 100 ms aren't over yet");
        s.in_front.send(true).unwrap();
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(s.batches.try_recv().unwrap().1, ["a:two"]);
        s.cancel.cancel();
        tokio::time::sleep(Duration::from_millis(1)).await;
        s.bus.publish(text("a", StreamBlock::TextDelta("late".into())));
        assert!(s.batches.recv().await.is_none(), "it stops when a new window subscribes");
    }

    #[test]
    fn text_is_joined_per_chat_without_changing_the_order() {
        let mut batch = Batch::default();
        let t = |s: &str| StreamBlock::TextDelta(s.into());
        let think = |s: &str| StreamBlock::ThoughtDelta(s.into());
        for (chat, block) in [
            ("a", think("h")), ("b", t("1")), ("a", think("m")), ("a", t("x")), ("b", t("2")),
            ("a", t("y")), ("a", StreamBlock::PromptEval { pct: 1.0, expected_ms: None }), ("a", t("z")), ("b", t("3")),
        ] {
            batch.push(text(chat, block));
        }
        assert_eq!(read(&batch.events), ["a?hm", "b:123", "a:xy", "a!", "a:z"]);
    }
}
