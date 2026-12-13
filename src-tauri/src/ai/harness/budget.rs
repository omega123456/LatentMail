use std::time::Duration;

use serde_json::Value;

use crate::ai::provider::{Thinking, ToolDefinition};

pub const CHARS_PER_TOKEN: f64 = 3.5;
pub const WORDS_PER_TOKEN: f64 = 0.75;
pub const SYSTEM_PROMPT_TOKEN_BUDGET: usize = 1_500;
pub const TOOL_REFERENCE_TOKEN_BUDGET: usize = 2_700;
pub const DEFAULT_ROUND_LIMIT: usize = 25;
pub const DEFAULT_MAX_CALLS_PER_ROUND: usize = 5;
pub const DEFAULT_PER_TOOL_TIMEOUT_SECONDS: i64 = 30;
pub const DEFAULT_PDF_TIMEOUT_SECONDS: i64 = 15;
pub const MAX_ANSWER_RESERVE_TOKENS: usize = 16_384;
pub const ANSWER_RESERVE_WINDOW_DIVISOR: usize = 8;
pub const THINKING_RESERVE_WINDOW_DIVISOR: usize = 4;
pub const SUMMARY_WINDOW_SHARE: f64 = 0.08;
pub const SUMMARY_WORD_ROUNDING: usize = 50;
pub const COMPACTION_MAX_TOKENS_HEADROOM: f64 = 1.25;
pub const TOOL_RESULT_HEADROOM: f64 = 1.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HarnessLimits {
    pub round_limit: usize,
    pub max_calls_per_round: usize,
    pub per_tool_timeout: Duration,
    pub pdf_timeout: Duration,
}

impl Default for HarnessLimits {
    fn default() -> Self {
        Self {
            round_limit: DEFAULT_ROUND_LIMIT,
            max_calls_per_round: DEFAULT_MAX_CALLS_PER_ROUND,
            per_tool_timeout: chrono::Duration::seconds(DEFAULT_PER_TOOL_TIMEOUT_SECONDS)
                .to_std()
                .unwrap_or_default(),
            pdf_timeout: chrono::Duration::seconds(DEFAULT_PDF_TIMEOUT_SECONDS)
                .to_std()
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextBudgets {
    pub context_window: usize,
    pub thinking: Thinking,
    pub reply_reserve: usize,
    pub compaction_trigger: usize,
    pub summary_word_limit: usize,
    pub compaction_max_tokens: usize,
    pub fixed_overhead: usize,
    pub per_tool_result_char_cap: usize,
}

impl ContextBudgets {
    pub fn derive(context_window: usize, requested: Thinking, fixed_overhead: usize) -> Self {
        let thinking = effective_thinking(context_window, requested);
        let reply_reserve = reply_reserve_tokens(context_window, thinking);
        let compaction_trigger = compaction_trigger_tokens(context_window, thinking);
        let summary_word_limit = summary_word_budget(context_window);
        let compaction_max = compaction_max_tokens(context_window);
        let char_cap = per_tool_result_char_cap(context_window, thinking, fixed_overhead);
        Self {
            context_window: context_window,
            thinking: thinking,
            reply_reserve: reply_reserve,
            compaction_trigger: compaction_trigger,
            summary_word_limit: summary_word_limit,
            compaction_max_tokens: compaction_max,
            fixed_overhead: fixed_overhead,
            per_tool_result_char_cap: char_cap,
        }
    }

    pub fn summary_request_limit(&self) -> usize {
        self.context_window
            .saturating_sub(self.compaction_max_tokens)
    }
}

pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    ((text.chars().count() as f64) / CHARS_PER_TOKEN).ceil() as usize
}

pub fn effective_thinking(context_window: usize, requested: Thinking) -> Thinking {
    if !requested.is_on() {
        return Thinking::OFF;
    }
    let thinking_ceiling = context_window / THINKING_RESERVE_WINDOW_DIVISOR;
    Thinking {
        level: requested.level,
        budget_tokens: requested.budget_tokens.min(thinking_ceiling),
    }
}

pub fn answer_reserve_tokens(context_window: usize) -> usize {
    (context_window / ANSWER_RESERVE_WINDOW_DIVISOR).min(MAX_ANSWER_RESERVE_TOKENS)
}

pub fn reply_reserve_tokens(context_window: usize, requested: Thinking) -> usize {
    let thinking = effective_thinking(context_window, requested);
    answer_reserve_tokens(context_window) + thinking.budget_tokens
}

pub fn summary_word_budget(context_window: usize) -> usize {
    let raw_words = (context_window as f64) * SUMMARY_WINDOW_SHARE * WORDS_PER_TOKEN;
    let rounded = (raw_words.floor() as usize / SUMMARY_WORD_ROUNDING) * SUMMARY_WORD_ROUNDING;
    rounded.max(SUMMARY_WORD_ROUNDING)
}

pub fn compaction_max_tokens(context_window: usize) -> usize {
    let words = summary_word_budget(context_window) as f64;
    ((words / WORDS_PER_TOKEN) * COMPACTION_MAX_TOKENS_HEADROOM).ceil() as usize
}

pub fn estimate_definitions_tokens(definitions: &[ToolDefinition]) -> usize {
    if definitions.is_empty() {
        return 0;
    }
    let payload = Value::Array(
        definitions
            .iter()
            .map(ToolDefinition::to_openai_json)
            .collect(),
    );
    estimate_tokens(&payload.to_string())
}

pub fn fixed_overhead_tokens(
    system_prompt: &str,
    tool_reference: &str,
    definitions: &[ToolDefinition],
) -> usize {
    estimate_tokens(system_prompt)
        + estimate_tokens(tool_reference)
        + estimate_definitions_tokens(definitions)
}

pub fn per_tool_result_char_cap(
    context_window: usize,
    thinking: Thinking,
    fixed_overhead: usize,
) -> usize {
    let reserve = reply_reserve_tokens(context_window, thinking);
    let available = context_window
        .saturating_sub(reserve)
        .saturating_sub(fixed_overhead);
    let per_result_tokens =
        (available as f64) / (DEFAULT_MAX_CALLS_PER_ROUND as f64) / TOOL_RESULT_HEADROOM;
    (per_result_tokens * CHARS_PER_TOKEN).floor() as usize
}

pub fn compaction_trigger_tokens(context_window: usize, thinking: Thinking) -> usize {
    context_window.saturating_sub(reply_reserve_tokens(context_window, thinking))
}

pub fn estimate_request_tokens(messages: &Value, definitions: Option<&[ToolDefinition]>) -> usize {
    let messages_tokens = estimate_tokens(&messages.to_string());
    let tools_tokens = definitions.map_or(0, estimate_definitions_tokens);
    messages_tokens + tools_tokens
}
