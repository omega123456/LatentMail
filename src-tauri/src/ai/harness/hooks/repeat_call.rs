use crate::ai::tools::LIST_TOOLS_NAME;

use super::{CandidateCall, HarnessHook, PreToolContext, PreToolDecision};

pub struct RepeatCallHook;

impl HarnessHook for RepeatCallHook {
    fn before_call(&self, call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> PreToolDecision {
        if called_earlier_in_round(call, context) {
            return PreToolDecision::Deny(format!(
                "You already called {} with this input in this round. Use that call's result.",
                call.tool
            ));
        }
        if called_earlier_in_question(call, context) {
            return PreToolDecision::Deny(format!(
                "You already called {} with this input. Its result is earlier in the conversation.",
                call.tool
            ));
        }
        PreToolDecision::Allow
    }
}

fn called_earlier_in_round(call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> bool {
    context
        .earlier_in_round
        .iter()
        .any(|earlier| earlier.tool == call.tool && earlier.canonical_key == call.input.key)
}

fn called_earlier_in_question(call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> bool {
    let lists_pinned_tools = call.tool == LIST_TOOLS_NAME && context.catalogue_pinned;
    if lists_pinned_tools {
        return true;
    }
    context
        .transcript
        .has_intact_call_in_current_exchange(call.tool, &call.input.key)
}
