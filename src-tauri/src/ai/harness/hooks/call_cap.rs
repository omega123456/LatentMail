use super::{CandidateCall, HarnessHook, PreToolContext, PreToolDecision};

pub struct CallCapHook;

impl HarnessHook for CallCapHook {
    fn before_call(&self, call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> PreToolDecision {
        let limit = context.limits.max_calls_per_round;
        if call.position < limit {
            return PreToolDecision::Allow;
        }
        PreToolDecision::Deny(format!(
            "Too many tool calls at once. Call at most {limit} tools per round."
        ))
    }
}
