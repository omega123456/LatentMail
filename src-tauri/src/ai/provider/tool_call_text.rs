use serde_json::Value;

use super::{
    reasoning::{first_tag, partial_tag_len},
    stream::ToolCall,
};

const OPEN_TAG: &str = "<tool_call>";
const CLOSE_TAG: &str = "</tool_call>";

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedTextCall {
    name: String,
    arguments: String,
}

#[derive(Default)]
pub struct ToolCallTextFilter {
    pending: String,
    inside: bool,
    current_block: String,
    calls: Vec<ParsedTextCall>,
}

impl ToolCallTextFilter {
    pub fn push(&mut self, delta: &str) -> String {
        self.pending.push_str(delta);
        let mut visible = String::new();
        while self.consume_next_tag(&mut visible) {}
        self.release_untagged(&mut visible);
        visible
    }

    pub fn flush(&mut self) -> String {
        if self.inside {
            self.pending.clear();
            self.current_block.clear();
            return String::new();
        }
        std::mem::take(&mut self.pending)
    }

    pub fn into_tool_calls(self) -> Vec<ToolCall> {
        self.calls
            .into_iter()
            .enumerate()
            .map(|(index, call)| ToolCall {
                id: format!("call_text_{}", index + 1),
                name: call.name,
                arguments: call.arguments,
            })
            .collect()
    }

    fn consume_next_tag(&mut self, visible: &mut String) -> bool {
        if self.inside {
            return self.consume_close_tag();
        }
        self.consume_open_tag(visible)
    }

    fn consume_open_tag(&mut self, visible: &mut String) -> bool {
        let Some(span) = first_tag(&self.pending, &[OPEN_TAG]) else {
            return false;
        };
        visible.push_str(&self.pending[..span.start]);
        self.pending.replace_range(..span.start + span.length, "");
        self.current_block.clear();
        self.inside = true;
        true
    }

    fn consume_close_tag(&mut self) -> bool {
        let Some(span) = first_tag(&self.pending, &[CLOSE_TAG]) else {
            return false;
        };
        self.current_block.push_str(&self.pending[..span.start]);
        self.pending.replace_range(..span.start + span.length, "");
        self.inside = false;
        if let Some(parsed) = parse_block(&self.current_block) {
            self.calls.push(parsed);
        }
        self.current_block.clear();
        true
    }

    fn release_untagged(&mut self, visible: &mut String) {
        if self.inside {
            let held = self.pending.len() - partial_tag_len(&self.pending, &[CLOSE_TAG]);
            self.current_block.push_str(&self.pending[..held]);
            self.pending.replace_range(..held, "");
            return;
        }
        let held = self.pending.len() - partial_tag_len(&self.pending, &[OPEN_TAG]);
        visible.push_str(&self.pending[..held]);
        self.pending.replace_range(..held, "");
    }
}

fn parse_block(raw: &str) -> Option<ParsedTextCall> {
    let parsed: Value = serde_json::from_str(raw.trim()).ok()?;
    let object = parsed.as_object()?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())?
        .to_owned();
    let arguments = match object.get("arguments") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => "{}".to_owned(),
        Some(other) => other.to_string(),
    };
    Some(ParsedTextCall {
        name: name,
        arguments: arguments,
    })
}
