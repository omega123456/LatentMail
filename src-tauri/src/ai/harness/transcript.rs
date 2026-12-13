use serde_json::{json, Value};

use crate::ai::{
    harness::prompt::{render_result_stub, render_summary_section},
    tools::{current_context::CURRENT_CONTEXT_NAME, LIST_TOOLS_NAME},
};

const SYNTHETIC_CALL_MESSAGE_COUNT: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedCatalogue {
    pub fingerprint: String,
    pub call_id: String,
    pub result_text: String,
    pub model_tool_names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextReading {
    pub call_id: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallRecord {
    pub call_id: String,
    pub tool: String,
    pub raw_arguments: String,
    pub canonical_key: Option<String>,
    pub input_json: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolResultRecord {
    pub call_id: String,
    pub tool: String,
    pub canonical_key: Option<String>,
    pub content: String,
    pub shown_references: Vec<usize>,
    pub intact: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptTurn {
    ToolRound {
        interim_text: Option<String>,
        calls: Vec<ToolCallRecord>,
        results: Vec<ToolResultRecord>,
    },
    AssistantText {
        text: String,
    },
    UserNotice {
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub question: String,
    pub context_reading: Option<ContextReading>,
    pub turns: Vec<TranscriptTurn>,
}

pub struct ExchangeStart {
    pub question: String,
    pub context_reading: Option<ContextReading>,
}

struct SyntheticCall<'a> {
    call_id: &'a str,
    tool: &'a str,
    result: &'a str,
}

pub struct ProviderMessagesInput<'a> {
    pub base_system_prompt: &'a str,
    pub summary: Option<&'a str>,
    pub pinned: Option<&'a PinnedCatalogue>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transcript {
    exchanges: Vec<Exchange>,
}

impl Transcript {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_exchange(&mut self, start: ExchangeStart) {
        self.exchanges.push(Exchange {
            question: start.question,
            context_reading: start.context_reading,
            turns: Vec::new(),
        });
    }

    pub fn pop_exchange(&mut self) -> Option<Exchange> {
        self.exchanges.pop()
    }

    pub fn exchanges(&self) -> &[Exchange] {
        &self.exchanges
    }

    pub fn exchange_count(&self) -> usize {
        self.exchanges.len()
    }

    pub fn current_exchange(&self) -> Option<&Exchange> {
        self.exchanges.last()
    }

    pub fn current_exchange_mut(&mut self) -> Option<&mut Exchange> {
        self.exchanges.last_mut()
    }

    pub fn push_turn(&mut self, turn: TranscriptTurn) {
        if let Some(exchange) = self.exchanges.last_mut() {
            exchange.turns.push(turn);
        }
    }

    pub fn message_count(&self) -> usize {
        self.exchanges
            .iter()
            .map(exchange_message_count)
            .sum()
    }

    pub(super) fn current_evidence_size(&self) -> usize {
        let Some(exchange) = self.current_exchange() else {
            return 0;
        };
        let intact_results: usize = exchange.turns.iter().map(|turn| match turn {
            TranscriptTurn::ToolRound { results, .. } => results.iter().filter(|result| result.intact).count(),
            _ => 0,
        }).sum();
        exchange.turns.len() + intact_results
    }

    pub fn has_intact_call_in_current_exchange(&self, tool: &str, canonical_key: &str) -> bool {
        let Some(exchange) = self.exchanges.last() else {
            return false;
        };
        exchange
            .turns
            .iter()
            .any(|turn| turn_has_intact_call(turn, tool, canonical_key))
    }

    pub fn to_provider_messages(&self, input: ProviderMessagesInput<'_>) -> Value {
        let mut messages = Vec::new();
        let system_content = compose_system_prompt(input.base_system_prompt, input.summary);
        messages.push(json!({
            "role": "system",
            "content": system_content,
        }));
        for (exchange_index, exchange) in self.exchanges.iter().enumerate() {
            let pinned_here = match exchange_index == 0 {
                true => input.pinned,
                false => None,
            };
            append_exchange_messages(&mut messages, exchange, pinned_here);
        }
        Value::Array(messages)
    }

    pub fn earlier_exchange_count(&self) -> usize {
        self.exchanges.len().saturating_sub(1)
    }

    pub fn older_current_turn_count(&self) -> usize {
        self.exchanges.last().map_or(0, Exchange::older_turn_count)
    }

    pub fn render_earlier_exchanges_labelled(
        &self,
        earlier_summary: Option<&str>,
        exchange_count: usize,
    ) -> Option<String> {
        let span = exchange_count.min(self.earlier_exchange_count());
        if span == 0 {
            return None;
        }
        let mut blocks = earlier_summary_blocks(earlier_summary);
        for exchange in &self.exchanges[..span] {
            append_exchange_blocks(&mut blocks, exchange);
        }
        Some(blocks.join("\n\n"))
    }

    pub fn render_current_older_rounds_labelled(
        &self,
        earlier_summary: Option<&str>,
        turn_count: usize,
    ) -> Option<String> {
        let span = turn_count.min(self.older_current_turn_count());
        if span == 0 {
            return None;
        }
        let current = self.exchanges.last()?;
        let mut blocks = earlier_summary_blocks(earlier_summary);
        for turn in &current.turns[..span] {
            append_turn_blocks(&mut blocks, turn);
        }
        Some(blocks.join("\n\n"))
    }

    pub fn drop_earlier_exchanges(&mut self, exchange_count: usize) {
        let span = exchange_count.min(self.earlier_exchange_count());
        self.exchanges.drain(..span);
    }

    pub fn drop_current_older_rounds(&mut self, turn_count: usize) {
        let span = turn_count.min(self.older_current_turn_count());
        if let Some(current) = self.exchanges.last_mut() {
            current.turns.drain(..span);
        }
    }

    pub fn stub_oldest_intact_result(&mut self) -> bool {
        let Some((current, earlier)) = self.exchanges.split_last_mut() else {
            return false;
        };
        if earlier.iter_mut().any(stub_first_intact_in_exchange) {
            return true;
        }
        let older_count = current.older_turn_count();
        current.turns[..older_count]
            .iter_mut()
            .any(stub_first_intact_in_turn)
    }

    pub fn drop_oldest_exchange(&mut self) -> bool {
        if self.exchanges.len() <= 1 {
            return false;
        }
        self.exchanges.remove(0);
        true
    }

    pub fn drop_oldest_current_turn(&mut self) -> bool {
        let has_older_turn = self.older_current_turn_count() > 0;
        self.drop_current_older_rounds(1);
        has_older_turn
    }
}

impl Exchange {
    pub fn latest_tool_round_index(&self) -> Option<usize> {
        self.turns.iter().rposition(is_tool_round)
    }

    pub fn older_turn_count(&self) -> usize {
        self.latest_tool_round_index().unwrap_or(0)
    }
}

fn is_tool_round(turn: &TranscriptTurn) -> bool {
    matches!(turn, TranscriptTurn::ToolRound { .. })
}

fn earlier_summary_blocks(earlier_summary: Option<&str>) -> Vec<String> {
    earlier_summary
        .filter(|text| !text.trim().is_empty())
        .map(|summary| format!("EARLIER SUMMARY:\n{summary}"))
        .into_iter()
        .collect()
}

pub fn compose_system_prompt(base_system_prompt: &str, summary: Option<&str>) -> String {
    let Some(summary_text) = summary.filter(|text| !text.trim().is_empty()) else {
        return base_system_prompt.to_owned();
    };
    let section = render_summary_section(summary_text);
    format!("{}\n\n{}", base_system_prompt.trim_end(), section.trim())
}

fn exchange_message_count(exchange: &Exchange) -> usize {
    let turn_messages: usize = exchange.turns.iter().map(turn_message_count).sum();
    let reading_messages = match exchange.context_reading {
        Some(_) => SYNTHETIC_CALL_MESSAGE_COUNT,
        None => 0,
    };
    1 + reading_messages + turn_messages
}

fn turn_message_count(turn: &TranscriptTurn) -> usize {
    match turn {
        TranscriptTurn::ToolRound { results, .. } => 1 + results.len(),
        TranscriptTurn::AssistantText { .. } | TranscriptTurn::UserNotice { .. } => 1,
    }
}

fn append_synthetic_call(messages: &mut Vec<Value>, call: SyntheticCall<'_>) {
    messages.push(json!({
        "role": "assistant",
        "content": Value::Null,
        "tool_calls": [{
            "id": call.call_id,
            "type": "function",
            "function": {
                "name": call.tool,
                "arguments": "{}",
            },
        }],
    }));
    messages.push(json!({
        "role": "tool",
        "tool_call_id": call.call_id,
        "content": call.result,
    }));
}

fn append_turn_messages(messages: &mut Vec<Value>, turn: &TranscriptTurn) {
    match turn {
        TranscriptTurn::ToolRound {
            interim_text,
            calls,
            results,
        } => {
            let content = interim_text
                .as_deref()
                .filter(|text| !text.is_empty())
                .map_or(Value::Null, |text| Value::String(text.to_owned()));
            let tool_calls: Vec<Value> = calls
                .iter()
                .map(|call| {
                    let arguments = match call.raw_arguments.trim().is_empty() {
                        true => "{}".to_owned(),
                        false => call.raw_arguments.clone(),
                    };
                    json!({
                        "id": call.call_id,
                        "type": "function",
                        "function": {
                            "name": call.tool,
                            "arguments": arguments,
                        },
                    })
                })
                .collect();
            messages.push(json!({
                "role": "assistant",
                "content": content,
                "tool_calls": tool_calls,
            }));
            for result in results {
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": result.call_id,
                    "content": result.content,
                }));
            }
        }
        TranscriptTurn::AssistantText { text } => {
            messages.push(json!({
                "role": "assistant",
                "content": text,
            }));
        }
        TranscriptTurn::UserNotice { text } => {
            messages.push(json!({
                "role": "user",
                "content": text,
            }));
        }
    }
}

fn append_exchange_blocks(blocks: &mut Vec<String>, exchange: &Exchange) {
    blocks.push(format!("USER:\n{}", exchange.question));
    if let Some(reading) = &exchange.context_reading {
        blocks.push(format!(
            "TOOL RESULT ({CURRENT_CONTEXT_NAME}):\n{}",
            reading.content
        ));
    }
    for turn in &exchange.turns {
        append_turn_blocks(blocks, turn);
    }
}

fn append_turn_blocks(blocks: &mut Vec<String>, turn: &TranscriptTurn) {
    match turn {
        TranscriptTurn::ToolRound {
            interim_text,
            calls,
            results,
        } => {
            if let Some(text) = interim_text.as_deref().filter(|value| !value.trim().is_empty()) {
                blocks.push(format!("ASSISTANT:\n{text}"));
            }
            for call in calls {
                blocks.push(format!("TOOL CALL: {} {}", call.tool, call.input_json));
            }
            for result in results {
                blocks.push(format!(
                    "TOOL RESULT ({}):\n{}",
                    result.tool, result.content
                ));
            }
        }
        TranscriptTurn::AssistantText { text } => {
            blocks.push(format!("ASSISTANT:\n{text}"));
        }
        TranscriptTurn::UserNotice { text } => {
            blocks.push(format!("USER:\n{text}"));
        }
    }
}

fn stub_first_intact_in_exchange(exchange: &mut Exchange) -> bool {
    exchange.turns.iter_mut().any(stub_first_intact_in_turn)
}

fn turn_has_intact_call(turn: &TranscriptTurn, tool: &str, canonical_key: &str) -> bool {
    let TranscriptTurn::ToolRound { results, .. } = turn else {
        return false;
    };
    results.iter().any(|result| {
        result.intact
            && result.tool == tool
            && result.canonical_key.as_deref() == Some(canonical_key)
    })
}

fn append_exchange_messages(
    messages: &mut Vec<Value>,
    exchange: &Exchange,
    pinned: Option<&PinnedCatalogue>,
) {
    messages.push(json!({
        "role": "user",
        "content": exchange.question,
    }));
    if let Some(catalogue) = pinned {
        append_synthetic_call(
            messages,
            SyntheticCall {
                call_id: &catalogue.call_id,
                tool: LIST_TOOLS_NAME,
                result: &catalogue.result_text,
            },
        );
    }
    if let Some(reading) = &exchange.context_reading {
        append_synthetic_call(
            messages,
            SyntheticCall {
                call_id: &reading.call_id,
                tool: CURRENT_CONTEXT_NAME,
                result: &reading.content,
            },
        );
    }
    for turn in &exchange.turns {
        append_turn_messages(messages, turn);
    }
}

fn stub_first_intact_in_turn(turn: &mut TranscriptTurn) -> bool {
    let TranscriptTurn::ToolRound { results, .. } = turn else {
        return false;
    };
    let Some(result) = results.iter_mut().find(|entry| entry.intact) else {
        return false;
    };
    result.content = render_result_stub(&result.tool, &result.shown_references);
    result.intact = false;
    true
}
