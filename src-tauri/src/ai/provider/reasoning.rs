use serde_json::{json, Map, Value};

fn full_reasoning_off_fields() -> Value {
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

fn none_effort_fields() -> Value {
    json!({"reasoning_effort": "none"})
}

fn low_effort_fields() -> Value {
    json!({"reasoning_effort": "low"})
}

const REASONING_OFF_TIERS: [fn() -> Value; 3] = [
    full_reasoning_off_fields,
    none_effort_fields,
    low_effort_fields,
];

pub const LAST_REASONING_TIER: usize = REASONING_OFF_TIERS.len();

pub fn reasoning_off_fields(tier: usize) -> Map<String, Value> {
    let Some(builder) = REASONING_OFF_TIERS.get(tier) else {
        return Map::new();
    };
    match builder() {
        Value::Object(map) => map,
        _ => Map::new(),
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
