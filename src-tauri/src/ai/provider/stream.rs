use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

use async_openai::{error::OpenAIError, types::stream::StreamResponse};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::storage::ThinkingLevel;

use super::{
    empty_answer, provider_error,
    reasoning::ThinkFilter,
    tool_call_text::ToolCallTextFilter,
    Provider, ProviderError, SendRequest, LENGTH_FINISH_REASON,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thinking {
    pub level: ThinkingLevel,
    pub budget_tokens: usize,
}

impl Thinking {
    pub const OFF: Self = Self {
        level: ThinkingLevel::None,
        budget_tokens: 0,
    };

    pub fn is_on(self) -> bool {
        self.level.is_on()
    }

    pub fn widely_supported(self) -> Self {
        Self {
            level: self.level.widely_supported(),
            budget_tokens: self.budget_tokens,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

impl ToolDefinition {
    pub fn to_openai_json(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters,
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

pub struct RoundRequest<'a> {
    pub model: &'a str,
    pub messages: Value,
    pub tools: Option<&'a [ToolDefinition]>,
    pub max_tokens: i64,
    pub thinking: Thinking,
    pub cancel: &'a AtomicBool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoundDelta<'a> {
    Text(&'a str),
    Thinking(&'a str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoundOutput {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub reasoned: bool,
    pub finish_reason: Option<String>,
    pub prompt_tokens: Option<usize>,
    pub cancelled: bool,
}

pub(super) async fn run_round(
    provider: &Provider,
    request: RoundRequest<'_>,
    on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send),
) -> Result<RoundOutput, ProviderError> {
    let tools_json = request
        .tools
        .filter(|tools| !tools.is_empty())
        .map(|tools| Value::Array(tools.iter().map(ToolDefinition::to_openai_json).collect()));
    let sent_tools = tools_json.is_some();
    let mut stream: StreamResponse<StreamChunk> = provider
        .send(
            SendRequest {
                model: request.model,
                messages: &request.messages,
                stream: true,
                max_tokens: request.max_tokens,
                response_format: None,
                tools: tools_json,
                thinking: request.thinking,
            },
            |body| async move { provider.client.chat().create_stream_byot(body).await },
        )
        .await?;
    let mut progress = RoundStreamProgress::new(request.thinking);
    while let Some(item) = next_uncancelled_item(&mut stream, request.cancel).await {
        let chunk = item.map_err(|error| provider_error(error, sent_tools))?;
        progress.absorb(chunk, on_delta)?;
    }
    if request.cancel.load(Ordering::SeqCst) {
        return Ok(progress.into_cancelled());
    }
    progress.finish(on_delta)
}

async fn next_uncancelled_item(
    stream: &mut StreamResponse<StreamChunk>,
    cancel: &AtomicBool,
) -> Option<Result<StreamChunk, OpenAIError>> {
    if cancel.load(Ordering::SeqCst) {
        return None;
    }
    let item = stream.next().await?;
    if cancel.load(Ordering::SeqCst) {
        return None;
    }
    Some(item)
}

#[derive(Default)]
struct PartialToolCall {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
struct ToolCallAccumulator {
    slots: BTreeMap<usize, PartialToolCall>,
}

impl ToolCallAccumulator {
    fn absorb(&mut self, fragment: StreamToolCall) {
        let slot_index = self.resolve_slot(&fragment);
        let entry = self.slots.entry(slot_index).or_default();
        if let Some(id) = fragment
            .id
            .filter(|value| entry.id.is_empty() && !value.is_empty())
        {
            entry.id = id;
        }
        let Some(function) = fragment.function else {
            return;
        };
        if let Some(name) = function
            .name
            .filter(|value| !value.is_empty() && entry.name != *value)
        {
            entry.name.push_str(&name);
        }
        if let Some(arguments) = function.arguments {
            entry.arguments.push_str(&value_to_arguments(arguments));
        }
    }

    fn resolve_slot(&self, fragment: &StreamToolCall) -> usize {
        if let Some(index) = fragment.index {
            return index;
        }
        if let Some(id) = fragment.id.as_deref().filter(|value| !value.is_empty()) {
            return self.slot_for_id(id);
        }
        self.slot_for_unindexed(fragment)
    }

    fn slot_for_id(&self, id: &str) -> usize {
        self.slots
            .iter()
            .find(|(_, slot)| slot.id == id)
            .map_or_else(|| self.next_slot_index(), |(existing_index, _)| *existing_index)
    }

    fn slot_for_unindexed(&self, fragment: &StreamToolCall) -> usize {
        let starts_named_call = fragment
            .function
            .as_ref()
            .and_then(|function| function.name.as_deref())
            .is_some_and(|name| !name.is_empty());
        let Some((last_index, last_slot)) = self.slots.iter().next_back() else {
            return 0;
        };
        if starts_named_call && !last_slot.name.is_empty() {
            return last_index + 1;
        }
        *last_index
    }

    fn next_slot_index(&self) -> usize {
        self.slots
            .keys()
            .next_back()
            .map_or(0, |last| last + 1)
    }

    fn finish(self) -> Vec<ToolCall> {
        self.slots
            .into_values()
            .filter(|slot| !slot.name.is_empty())
            .enumerate()
            .map(|(position, slot)| {
                let id = match slot.id.is_empty() {
                    true => format!("call_{}", position + 1),
                    false => slot.id,
                };
                ToolCall {
                    id: id,
                    name: slot.name,
                    arguments: slot.arguments,
                }
            })
            .collect()
    }
}

fn value_to_arguments(value: Value) -> String {
    match value {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

struct RoundStreamProgress {
    thinking: Thinking,
    think: ThinkFilter,
    tool_text: ToolCallTextFilter,
    tool_calls: ToolCallAccumulator,
    text: String,
    reasoned: bool,
    finish_reason: Option<String>,
    prompt_tokens: Option<usize>,
}

impl RoundStreamProgress {
    fn new(thinking: Thinking) -> Self {
        Self {
            thinking: thinking,
            think: ThinkFilter::default(),
            tool_text: ToolCallTextFilter::default(),
            tool_calls: ToolCallAccumulator::default(),
            text: String::new(),
            reasoned: false,
            finish_reason: None,
            prompt_tokens: None,
        }
    }

    fn absorb(
        &mut self,
        chunk: StreamChunk,
        on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send),
    ) -> Result<(), ProviderError> {
        if chunk.stream_ended_without_done_marker {
            tracing::debug!(target: "ai", "chat stream ended without a done marker");
            return Err(ProviderError::Response);
        }
        if let Some(count) = chunk.prompt_tokens() {
            self.prompt_tokens = Some(count);
        }
        let Some(choice) = chunk.choices.into_iter().next() else {
            return Ok(());
        };
        if let Some(reason) = choice.finish_reason.filter(|value| !value.is_empty()) {
            self.finish_reason = Some(reason);
        }
        let Some(delta) = choice.delta else {
            return Ok(());
        };
        self.absorb_reasoning(&delta, on_delta);
        self.absorb_tool_calls(delta.tool_calls);
        if let Some(content) = delta.content.filter(|value| !value.is_empty()) {
            self.absorb_content(&content, on_delta);
        }
        Ok(())
    }

    fn absorb_reasoning(
        &mut self,
        delta: &StreamMessageDelta,
        on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send),
    ) {
        let reasoning = delta
            .reasoning
            .as_deref()
            .filter(|value| !value.is_empty())
            .or_else(|| {
                delta
                    .reasoning_content
                    .as_deref()
                    .filter(|value| !value.is_empty())
            });
        let Some(text) = reasoning else {
            return;
        };
        self.emit_thinking(text, on_delta);
    }

    fn absorb_tool_calls(&mut self, fragments: Option<Vec<StreamToolCall>>) {
        let Some(fragments) = fragments else {
            return;
        };
        for fragment in fragments {
            self.tool_calls.absorb(fragment);
        }
    }

    fn absorb_content(
        &mut self,
        content: &str,
        on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send),
    ) {
        let split = self.think.push(content);
        if !split.thinking.is_empty() {
            self.emit_thinking(&split.thinking, on_delta);
        }
        if !split.visible.is_empty() {
            let visible = self.tool_text.push(&split.visible);
            self.emit_text(&visible, on_delta);
        }
    }

    fn emit_thinking(&mut self, text: &str, on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send)) {
        self.reasoned = true;
        if self.thinking.is_on() {
            on_delta(RoundDelta::Thinking(text));
        }
    }

    fn emit_text(&mut self, text: &str, on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send)) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        on_delta(RoundDelta::Text(text));
    }

    fn into_cancelled(self) -> RoundOutput {
        RoundOutput {
            text: self.text,
            tool_calls: Vec::new(),
            reasoned: self.reasoned,
            finish_reason: self.finish_reason,
            prompt_tokens: None,
            cancelled: true,
        }
    }

    fn finish(
        mut self,
        on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send),
    ) -> Result<RoundOutput, ProviderError> {
        let flushed = self.think.flush();
        if !flushed.thinking.is_empty() {
            self.emit_thinking(&flushed.thinking, on_delta);
        }
        if !flushed.visible.is_empty() {
            let visible = self.tool_text.push(&flushed.visible);
            self.emit_text(&visible, on_delta);
        }
        let trailing = self.tool_text.flush();
        self.emit_text(&trailing, on_delta);

        let native_calls = self.tool_calls.finish();
        let tool_calls = match native_calls.is_empty() {
            true => self.tool_text.into_tool_calls(),
            false => native_calls,
        };
        if self.text.is_empty() && tool_calls.is_empty() {
            let truncated = self.finish_reason.as_deref() == Some(LENGTH_FINISH_REASON);
            return Err(empty_answer(self.reasoned, truncated));
        }
        Ok(RoundOutput {
            text: self.text,
            tool_calls: tool_calls,
            reasoned: self.reasoned,
            finish_reason: self.finish_reason,
            prompt_tokens: self.prompt_tokens,
            cancelled: false,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
    #[serde(default)]
    stream_ended_without_done_marker: bool,
    #[serde(default)]
    usage: Value,
}

impl StreamChunk {
    fn prompt_tokens(&self) -> Option<usize> {
        let count = self.usage.get("prompt_tokens")?.as_u64()?;
        usize::try_from(count).ok().filter(|tokens| *tokens > 0)
    }
}

#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamMessageDelta>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct StreamMessageDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<StreamToolCall>>,
}

#[derive(Deserialize)]
struct StreamToolCall {
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<StreamFunctionDelta>,
}

#[derive(Deserialize)]
struct StreamFunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<Value>,
}
