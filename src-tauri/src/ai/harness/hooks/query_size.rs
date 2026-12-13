use super::{parsed_search_query, CandidateCall, HarnessHook, PreToolContext, PreToolDecision};

pub const MAX_SEARCH_TEXT_TERMS: usize = 8;
const TOO_MANY_WORDS_MESSAGE: &str = "This search has too many words. Every word must appear in the email, so long queries find nothing. Use 1 to 3 key words and few exclusions.";

pub struct QuerySizeHook;

impl HarnessHook for QuerySizeHook {
    fn before_call(&self, call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> PreToolDecision {
        let Some(parsed) = parsed_search_query(call, context.now) else {
            return PreToolDecision::Allow;
        };
        let term_count = parsed.includes.len() + parsed.excludes.len();
        if term_count <= MAX_SEARCH_TEXT_TERMS {
            return PreToolDecision::Allow;
        }
        PreToolDecision::Deny(TOO_MANY_WORDS_MESSAGE.to_owned())
    }
}
