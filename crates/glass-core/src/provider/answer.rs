//! One answer from LM Studio, over either of its two addresses for chats.
//!
//! `/api/v1/chat` tells how far the model has read, which takes minutes with a long file. But it
//! takes one message: for more of them it would have to keep the chat itself. So a chat's first
//! message goes there and every later one to `/v1/chat/completions`, as does everything when
//! LM Studio is too old for the new address. What comes back means the same either way.
use super::lmstudio::{ThinkTagParser, extract_error_detail};
use super::{RunStats, StreamBlock};
use futures::StreamExt;
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::Sender;
use tokio::time::timeout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Address {
    /// `/api/v1/chat`
    New,
    /// `/v1/chat/completions`
    Old,
}

/// Everything about a question that doesn't depend on the address.
pub(super) struct Asking {
    pub client: reqwest::Client,
    pub base_url: String,
    pub model_id: String,
    pub max_tokens: Option<u32>,
    pub starts_in_think: bool,
    /// How long to wait for the first piece of the answer, and between two of them
    pub first_wait: Duration,
    pub next_wait: Duration,
    pub blocks: Sender<StreamBlock>,
    /// Set once LM Studio has said its last word, so nothing is broken off any more
    pub over: AtomicBool,
}

/// Why there is no whole answer.
enum Stopped {
    /// LM Studio is too old for this address
    NoSuchAddress,
    /// Nobody listens any more. Dropping the request is what makes LM Studio stop
    HungUp,
    Failed(String),
}

impl Asking {
    /// Passes the answer on, or the reason why there is none. False when LM Studio doesn't have
    /// the address. `thinking` is one of the model's own settings for how much it should think.
    pub async fn ask(&self, address: Address, body: Value, thinking: Option<&str>) -> bool {
        match self.answer(address, body, thinking).await {
            Err(Stopped::NoSuchAddress) => return false,
            Err(Stopped::Failed(why)) => {
                let _ = self.blocks.send(StreamBlock::Error(why)).await;
            }
            Ok(()) | Err(Stopped::HungUp) => {}
        }
        true
    }

    async fn answer(
        &self,
        address: Address,
        body: Value,
        thinking: Option<&str>,
    ) -> Result<(), Stopped> {
        let mut answer = Answer::new(address, self);
        let mut stream = self.send(address, body, thinking).await?.bytes_stream();
        // Split at line ends only, or a character that arrives in two pieces would break
        let mut unread: Vec<u8> = Vec::with_capacity(4096);
        loop {
            let begun = answer.first_piece_ms.is_some();
            let wait = if begun { self.next_wait } else { self.first_wait };
            let bytes = match timeout(wait, stream.next()).await {
                Ok(None) => break,
                Ok(Some(Ok(bytes))) => bytes,
                // Everything is there, only the connection wasn't closed properly
                _ if answer.complete => break,
                Ok(Some(Err(err))) => {
                    tracing::warn!("LM Studio broke off an answer: {err}");
                    return Err(failed("LM Studio broke off the answer. Try again."));
                }
                Err(_) => {
                    let when =
                        if begun { "in the middle of the answer" } else { "before the answer began" };
                    return Err(Stopped::Failed(format!(
                        "LM Studio stopped answering {when}: nothing came for {} seconds. Try again; if that doesn't help, restart LM Studio.",
                        wait.as_secs()
                    )));
                }
            };
            unread.extend_from_slice(&bytes);
            while let Some(end) = unread.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = unread.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                let Some(data) = line.trim().strip_prefix("data:") else { continue };
                let said = answer.hear(data.trim());
                if said.is_err() || answer.complete {
                    self.over.store(true, Ordering::Relaxed);
                }
                self.pass_on(said?).await?;
            }
        }
        self.over.store(true, Ordering::Relaxed);
        self.pass_on(answer.tags.flush().map(block).into_iter().collect()).await?;
        if let Some(problem) = answer.problem() {
            return Err(failed(problem));
        }
        // It answered straight away instead of thinking first
        if answer.tags.unconfirmed() && !answer.cut_off {
            self.pass_on(vec![StreamBlock::ReasoningWasAnswer]).await?;
        }
        self.pass_on(vec![StreamBlock::RunStats(answer.figures())]).await
    }

    async fn pass_on(&self, blocks: Vec<StreamBlock>) -> Result<(), Stopped> {
        for block in blocks {
            self.blocks.send(block).await.map_err(|_| Stopped::HungUp)?;
        }
        Ok(())
    }

    async fn send(
        &self,
        address: Address,
        mut body: Value,
        mut thinking: Option<&str>,
    ) -> Result<reqwest::Response, Stopped> {
        let (path, field) = match address {
            Address::New => ("/api/v1/chat", "reasoning"),
            Address::Old => ("/v1/chat/completions", "reasoning_effort"),
        };
        let url = format!("{}{path}", self.base_url);
        loop {
            if let Some(level) = thinking {
                body[field] = json!(match (address, level) {
                    (Address::Old, "off") => "none",
                    (Address::Old, "on") => "medium",
                    _ => level,
                });
            }
            let sent = timeout(self.first_wait, self.client.post(&url).json(&body).send()).await;
            let resp = match sent {
                Ok(Ok(resp)) => resp,
                Ok(Err(err)) => {
                    self.over.store(true, Ordering::Relaxed);
                    return Err(Stopped::Failed(format!("LM Studio unreachable: {err}")));
                }
                // It may still be reading, so asking the other address now would make it read twice
                Err(_) => {
                    return Err(Stopped::Failed(format!(
                        "LM Studio didn't answer within {} seconds. Try again; if that doesn't help, restart LM Studio.",
                        self.first_wait.as_secs()
                    )));
                }
            };
            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }
            let missing = [StatusCode::NOT_FOUND, StatusCode::METHOD_NOT_ALLOWED].contains(&status);
            if missing && address == Address::New {
                return Err(Stopped::NoSuchAddress);
            }
            // Which levels a model takes isn't documented, so ask again without one
            if status.is_client_error() && thinking.take().is_some() {
                tracing::warn!("LM Studio refused the reasoning setting; using the default");
                if let Some(fields) = body.as_object_mut() {
                    fields.remove(field);
                }
                continue;
            }
            self.over.store(true, Ordering::Relaxed);
            let detail = extract_error_detail(&resp.text().await.unwrap_or_default());
            return Err(Stopped::Failed(if detail.is_empty() {
                format!("LM Studio returned HTTP {status}")
            } else {
                format!("LM Studio returned HTTP {status}: {detail}")
            }));
        }
    }
}

fn failed(why: &str) -> Stopped {
    Stopped::Failed(why.to_string())
}

fn block((is_thought, text): (bool, String)) -> StreamBlock {
    if is_thought { StreamBlock::ThoughtDelta(text) } else { StreamBlock::TextDelta(text) }
}

/// An answer as far as it has come.
struct Answer {
    address: Address,
    model_id: String,
    max_tokens: Option<u32>,
    tags: ThinkTagParser,
    started: Instant,
    first_piece_ms: Option<u32>,
    pieces: u32,
    read_tokens: u32,
    written_tokens: Option<u32>,
    tok_per_sec: Option<f32>,
    /// LM Studio has said more than that the chat starts
    begun: bool,
    cut_off: bool,
    complete: bool,
}

impl Answer {
    fn new(address: Address, asking: &Asking) -> Self {
        Self {
            address,
            model_id: asking.model_id.clone(),
            max_tokens: asking.max_tokens,
            tags: ThinkTagParser::new(asking.starts_in_think),
            started: Instant::now(),
            first_piece_ms: None,
            pieces: 0,
            read_tokens: 0,
            written_tokens: None,
            tok_per_sec: None,
            begun: false,
            cut_off: false,
            complete: false,
        }
    }

    /// Takes in one message of the stream and returns what to pass on.
    fn hear(&mut self, data: &str) -> Result<Vec<StreamBlock>, Stopped> {
        if data == "[DONE]" {
            self.complete = true;
        }
        // Anything that isn't JSON says nothing
        let said: Value = serde_json::from_str(data).unwrap_or_default();
        if said["type"] == "error" || !said["error"].is_null() {
            let detail = extract_error_detail(&said.to_string());
            return Err(Stopped::Failed(format!("LM Studio stream error: {detail}")));
        }
        Ok(match self.address {
            Address::New => self.hear_new(&said),
            Address::Old => self.hear_old(&said),
        })
    }

    fn hear_new(&mut self, said: &Value) -> Vec<StreamBlock> {
        let kind = said["type"].as_str().unwrap_or_default();
        let text = said["content"].as_str().unwrap_or_default();
        let pct = said["progress"].as_f64().map(|p| (p * 100.0).clamp(0.0, 100.0) as f32);
        self.begun |= kind != "chat.start";
        match (kind, pct) {
            ("model_load.progress", Some(pct)) => {
                vec![StreamBlock::LoadProgress { pct, model_id: self.model_id.clone() }]
            }
            ("prompt_processing.progress", Some(pct)) => {
                vec![StreamBlock::PromptEval { pct, expected_ms: None }]
            }
            ("reasoning.delta", _) => self.thought(text),
            ("message.delta", _) => self.text(text),
            ("chat.end", _) => {
                self.end_of_new(&said["result"]["stats"]);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn end_of_new(&mut self, stats: &Value) {
        let count = |name: &str| stats[name].as_u64().map(|n| n as u32);
        self.complete = true;
        self.read_tokens = count("input_tokens").unwrap_or(0);
        self.written_tokens = count("total_output_tokens");
        // Why it ended isn't said. An answer that was cut off has all the tokens it was allowed
        self.cut_off = self.written_tokens.zip(self.max_tokens).is_some_and(|(n, most)| n >= most);
        self.tok_per_sec = stats["tokens_per_second"].as_f64().map(|n| n as f32);
        if let Some(seconds) = stats["time_to_first_token_seconds"].as_f64() {
            self.first_piece_ms = Some((seconds * 1000.0).round() as u32);
        }
    }

    fn hear_old(&mut self, said: &Value) -> Vec<StreamBlock> {
        let count = |name: &str| said["usage"][name].as_u64().map(|n| n as u32);
        self.read_tokens = count("prompt_tokens").unwrap_or(self.read_tokens);
        self.written_tokens = count("completion_tokens").or(self.written_tokens);
        let choice = &said["choices"][0];
        if let Some(why) = choice["finish_reason"].as_str() {
            self.complete = true;
            self.cut_off = why == "length";
        }
        let part = |name: &str| choice["delta"][name].as_str();
        let thought = part("reasoning_content").or(part("reasoning")).unwrap_or_default();
        let mut blocks = self.thought(thought);
        blocks.extend(self.text(part("content").unwrap_or_default()));
        blocks
    }

    fn thought(&mut self, text: &str) -> Vec<StreamBlock> {
        if text.is_empty() {
            return Vec::new();
        }
        self.count_piece();
        self.tags.on_native_reasoning();
        vec![StreamBlock::ThoughtDelta(text.to_string())]
    }

    fn text(&mut self, text: &str) -> Vec<StreamBlock> {
        if text.is_empty() {
            return Vec::new();
        }
        self.count_piece();
        self.tags.push(text).into_iter().map(block).collect()
    }

    fn count_piece(&mut self) {
        self.pieces += 1;
        self.first_piece_ms.get_or_insert(self.started.elapsed().as_millis() as u32);
    }

    /// What is wrong with an answer whose stream has ended.
    fn problem(&self) -> Option<&'static str> {
        if self.pieces == 0 && self.cut_off {
            Some("The prompt filled the model's whole context, leaving no room for an answer")
        } else if self.pieces == 0 && self.complete {
            Some("LM Studio returned an empty reply")
        } else if self.address == Address::New && !self.begun {
            // The old address gives the reason; this one just closes
            Some("LM Studio didn't take this text and doesn't say why. Most often it is longer than the model's context.")
        } else if !self.complete {
            Some("LM Studio closed the stream unexpectedly before completion")
        } else {
            None
        }
    }

    fn figures(&self) -> RunStats {
        let total_ms = self.started.elapsed().as_millis() as u64;
        let ttft_ms = self.first_piece_ms.unwrap_or(total_ms as u32);
        let output_tokens = self.written_tokens.unwrap_or(self.pieces);
        // Without the time it took to read
        let writing_ms = total_ms.saturating_sub(ttft_ms as u64).max(50);
        let measured = output_tokens as f32 / (writing_ms as f32 / 1000.0);
        RunStats {
            tok_per_sec: (self.tok_per_sec.unwrap_or(measured) * 10.0).round() / 10.0,
            ttft_ms,
            prompt_tokens: self.read_tokens,
            output_tokens,
            total_ms,
            response_id: None,
            truncated: self.cut_off,
        }
    }
}
