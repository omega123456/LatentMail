use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Map, Value};

use super::stream::Thinking;

type TierFields = fn(Thinking) -> Value;

fn full_reasoning_off_fields(_thinking: Thinking) -> Value {
    json!({
        "reasoning_effort": "none",
        "reasoning": {"enabled": false, "exclude": true},
        "thinking": {"type": "disabled", "budget_tokens": 0},
        "enable_thinking": false,
        "think": false,
        "thinking_budget": 0,
        "reasoning_budget": 0,
        "thinking_budget_tokens": 0,
        "chat_template_kwargs": {"enable_thinking": false, "thinking": false, "reasoning": false},
        "google": {"thinking_config": {"thinking_budget": 0, "include_thoughts": false}},
    })
}

fn none_effort_fields(_thinking: Thinking) -> Value {
    json!({"reasoning_effort": "none"})
}

fn low_effort_fields(_thinking: Thinking) -> Value {
    json!({"reasoning_effort": "low"})
}

fn full_reasoning_on_fields(thinking: Thinking) -> Value {
    let effort = thinking.level.as_str();
    let budget = thinking.budget_tokens;
    json!({
        "reasoning_effort": effort,
        "reasoning": {"enabled": true, "effort": effort},
        "thinking": {"type": "enabled", "budget_tokens": budget},
        "enable_thinking": true,
        "think": true,
        "thinking_budget": budget,
        "reasoning_budget": budget,
        "thinking_budget_tokens": budget,
        "chat_template_kwargs": {"enable_thinking": true, "thinking": true, "reasoning_effort": effort},
        "google": {"thinking_config": {"thinking_budget": budget, "include_thoughts": true}},
    })
}

fn widely_supported_full_reasoning_on_fields(thinking: Thinking) -> Value {
    full_reasoning_on_fields(thinking.widely_supported())
}

fn level_effort_fields(thinking: Thinking) -> Value {
    json!({"reasoning_effort": thinking.level.as_str()})
}

fn widely_supported_effort_fields(thinking: Thinking) -> Value {
    level_effort_fields(thinking.widely_supported())
}

const REASONING_OFF_TIERS: [TierFields; 3] = [
    full_reasoning_off_fields,
    none_effort_fields,
    low_effort_fields,
];

const REASONING_ON_TIERS: [TierFields; 4] = [
    full_reasoning_on_fields,
    widely_supported_full_reasoning_on_fields,
    level_effort_fields,
    widely_supported_effort_fields,
];

fn tier_fields(tiers: &[TierFields], thinking: Thinking, tier: usize) -> Map<String, Value> {
    let Some(builder) = tiers.get(tier) else {
        return Map::new();
    };
    match builder(thinking) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

pub fn reasoning_off_fields(tier: usize) -> Map<String, Value> {
    tier_fields(&REASONING_OFF_TIERS, Thinking::OFF, tier)
}

pub fn reasoning_on_fields(thinking: Thinking, tier: usize) -> Map<String, Value> {
    tier_fields(&REASONING_ON_TIERS, thinking, tier)
}

pub(super) struct ReasoningLadder {
    tiers: &'static [TierFields],
    sticky_tier: AtomicUsize,
}

impl ReasoningLadder {
    fn new(tiers: &'static [TierFields]) -> Self {
        Self {
            tiers: tiers,
            sticky_tier: AtomicUsize::new(0),
        }
    }

    pub(super) fn current_tier(&self) -> usize {
        self.sticky_tier.load(Ordering::SeqCst)
    }

    pub(super) fn fields(&self, thinking: Thinking, tier: usize) -> Map<String, Value> {
        tier_fields(self.tiers, thinking, tier)
    }

    pub(super) fn has_tier_below(&self, tier: usize) -> bool {
        tier < self.tiers.len()
    }

    pub(super) fn step_down_from(&self, thinking: Thinking, tier: usize) -> usize {
        let rejected_fields = self.fields(thinking, tier);
        let send_nothing_tier = self.tiers.len();
        let sends_different_fields =
            |candidate: &usize| self.fields(thinking, *candidate) != rejected_fields;
        let next_tier = (tier + 1..send_nothing_tier)
            .find(sends_different_fields)
            .unwrap_or(send_nothing_tier);
        self.sticky_tier.store(next_tier, Ordering::SeqCst);
        next_tier
    }
}

pub(super) struct ReasoningLadders {
    off: ReasoningLadder,
    on: ReasoningLadder,
}

impl Default for ReasoningLadders {
    fn default() -> Self {
        Self {
            off: ReasoningLadder::new(&REASONING_OFF_TIERS),
            on: ReasoningLadder::new(&REASONING_ON_TIERS),
        }
    }
}

impl ReasoningLadders {
    pub(super) fn for_thinking(&self, thinking: Thinking) -> &ReasoningLadder {
        if thinking.is_on() {
            return &self.on;
        }
        &self.off
    }
}

const THINK_OPEN: [&str; 3] = ["<think>", "<thinking>", "<reasoning>"];
const THINK_CLOSE: [&str; 3] = ["</think>", "</thinking>", "</reasoning>"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SplitDelta {
    pub visible: String,
    pub thinking: String,
}

#[derive(Default)]
pub struct ThinkFilter {
    pending: String,
    inside: bool,
}

pub(super) struct TagSpan {
    pub(super) start: usize,
    pub(super) length: usize,
}

impl ThinkFilter {
    fn active_tags(&self) -> [&'static str; 3] {
        if self.inside {
            return THINK_CLOSE;
        }
        THINK_OPEN
    }

    pub fn push(&mut self, delta: &str) -> SplitDelta {
        self.pending.push_str(delta);
        let mut output = SplitDelta::default();
        while self.consume_next_tag(&mut output) {}
        self.release_untagged_text(&mut output);
        output
    }

    fn consume_next_tag(&mut self, output: &mut SplitDelta) -> bool {
        let tags = self.active_tags();
        let Some(span) = first_tag(&self.pending, &tags) else {
            return false;
        };
        self.route_prefix(output, span.start);
        self.pending.replace_range(..span.start + span.length, "");
        self.inside = !self.inside;
        true
    }

    fn release_untagged_text(&mut self, output: &mut SplitDelta) {
        let tags = self.active_tags();
        let held = self.pending.len() - partial_tag_len(&self.pending, &tags);
        self.route_prefix(output, held);
        self.pending.replace_range(..held, "");
    }

    fn route_prefix(&self, output: &mut SplitDelta, end: usize) {
        if self.inside {
            output.thinking.push_str(&self.pending[..end]);
            return;
        }
        output.visible.push_str(&self.pending[..end]);
    }

    pub fn flush(&mut self) -> SplitDelta {
        let remaining = std::mem::take(&mut self.pending);
        if self.inside {
            return SplitDelta {
                visible: String::new(),
                thinking: remaining,
            };
        }
        SplitDelta {
            visible: remaining,
            thinking: String::new(),
        }
    }
}

pub fn strip_think_blocks(text: &str) -> String {
    let mut filter = ThinkFilter::default();
    let mut stripped = filter.push(text).visible;
    stripped.push_str(&filter.flush().visible);
    stripped.trim().to_owned()
}

pub(super) fn first_tag(text: &str, tags: &[&str]) -> Option<TagSpan> {
    tags.iter()
        .filter_map(|tag| {
            text.find(tag).map(|start| TagSpan {
                start: start,
                length: tag.len(),
            })
        })
        .min_by_key(|span| span.start)
}

pub(super) fn partial_tag_len(text: &str, tags: &[&str]) -> usize {
    tags.iter()
        .flat_map(|tag| (1..tag.len()).filter(|end| text.ends_with(&tag[..*end])))
        .max()
        .unwrap_or(0)
}
