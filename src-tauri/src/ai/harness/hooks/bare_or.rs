use super::{parsed_search_query, CandidateCall, HarnessHook, PreToolContext, PreToolDecision};

const OR_WORD: &str = "OR";
const NO_OR_MESSAGE: &str = "There is no OR in a search query. It would be searched as the word \"OR\". Run one search per word instead.";

pub struct BareOrHook;

impl HarnessHook for BareOrHook {
    fn before_call(&self, call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> PreToolDecision {
        let Some(parsed) = parsed_search_query(call, context.now) else {
            return PreToolDecision::Allow;
        };
        let uses_or = parsed.includes.iter().any(|word| word == OR_WORD);
        if !uses_or {
            return PreToolDecision::Allow;
        }
        PreToolDecision::Deny(NO_OR_MESSAGE.to_owned())
    }
}
