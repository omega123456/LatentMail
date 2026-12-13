mod bare_or;
mod call_cap;
mod query_size;
mod repeat_call;
mod search_stall;
mod tool_error_retry;
mod zero_result_narrowing;
mod zero_result_streak;

use chrono::{DateTime, Utc};

use crate::{
    ai::tools::{
        search_messages::{SearchMessagesArgs, SEARCH_MESSAGES_NAME},
        CanonicalInput, ToolOutcome, ToolOutcomeStatus,
    },
    search::query::{self, ParsedQuery},
};

use super::{budget::HarnessLimits, transcript::Transcript, transcript::ToolResultRecord};

pub use self::{
    bare_or::BareOrHook,
    call_cap::CallCapHook,
    query_size::{QuerySizeHook, MAX_SEARCH_TEXT_TERMS},
    repeat_call::RepeatCallHook,
    search_stall::SearchStallHook,
    tool_error_retry::ToolErrorRetryHook,
    zero_result_narrowing::ZeroResultNarrowingHook,
    zero_result_streak::{ZeroResultStreakHook, ZERO_RESULT_STREAK_LIMIT},
};

const NOTICE_SEPARATOR: &str = "\n\n";

pub struct SearchPage {
    pub arguments: SearchMessagesArgs,
    pub total: usize,
}

pub enum Observation {
    Page(SearchPage),
    Denied,
    Failure,
    Unrelated,
}

impl Observation {
    pub fn executed(
        tool: &str,
        arguments: Option<SearchMessagesArgs>,
        outcome: &ToolOutcome,
    ) -> Self {
        if outcome.status != ToolOutcomeStatus::Done {
            return Self::Failure;
        }
        if tool != SEARCH_MESSAGES_NAME {
            return Self::Unrelated;
        }
        let page = arguments.zip(outcome.display.count);
        let Some((arguments, total)) = page else {
            return Self::Failure;
        };
        Self::Page(SearchPage {
            arguments: arguments,
            total: total,
        })
    }
}

pub struct BatchResult {
    pub record: ToolResultRecord,
    pub observation: Observation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreToolDecision {
    Allow,
    Deny(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostRoundDecision {
    Continue,
    Notice(String),
    Answer,
}

pub struct CandidateCall<'a> {
    pub tool: &'a str,
    pub input: &'a CanonicalInput,
    pub position: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedCall {
    pub tool: String,
    pub canonical_key: String,
}

pub struct PreToolContext<'a> {
    pub transcript: &'a Transcript,
    pub catalogue_pinned: bool,
    pub earlier_in_round: &'a [AcceptedCall],
    pub limits: &'a HarnessLimits,
    pub now: DateTime<Utc>,
}

pub trait HarnessHook: Send + Sync {
    fn before_call(&self, _call: &CandidateCall<'_>, _context: &PreToolContext<'_>) -> PreToolDecision {
        PreToolDecision::Allow
    }

    fn after_round(&mut self, _batch: &mut [BatchResult]) -> PostRoundDecision {
        PostRoundDecision::Continue
    }

    fn on_evidence_replaced(&mut self) {}
}

pub struct HookSet {
    hooks: Vec<Box<dyn HarnessHook>>,
}

impl HookSet {
    pub fn new(hooks: Vec<Box<dyn HarnessHook>>) -> Self {
        Self { hooks: hooks }
    }

    pub fn standard() -> Self {
        Self::new(vec![
            Box::new(CallCapHook),
            Box::new(RepeatCallHook),
            Box::new(BareOrHook),
            Box::new(QuerySizeHook),
            Box::new(ZeroResultNarrowingHook::default()),
            Box::new(ZeroResultStreakHook::default()),
            Box::new(ToolErrorRetryHook::default()),
            Box::new(SearchStallHook::default()),
        ])
    }

    pub fn before_call(&self, call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> PreToolDecision {
        self.hooks
            .iter()
            .map(|hook| hook.before_call(call, context))
            .find(|decision| *decision != PreToolDecision::Allow)
            .unwrap_or(PreToolDecision::Allow)
    }

    pub fn after_round(&mut self, batch: &mut [BatchResult]) -> PostRoundDecision {
        let decisions: Vec<PostRoundDecision> = self
            .hooks
            .iter_mut()
            .map(|hook| hook.after_round(batch))
            .collect();
        combine_post_round(decisions)
    }

    pub fn on_evidence_replaced(&mut self) {
        for hook in &mut self.hooks {
            hook.on_evidence_replaced();
        }
    }
}

fn combine_post_round(decisions: Vec<PostRoundDecision>) -> PostRoundDecision {
    if decisions.contains(&PostRoundDecision::Answer) {
        return PostRoundDecision::Answer;
    }
    let notices: Vec<String> = decisions
        .into_iter()
        .filter_map(|decision| match decision {
            PostRoundDecision::Notice(text) => Some(text),
            _ => None,
        })
        .collect();
    if notices.is_empty() {
        return PostRoundDecision::Continue;
    }
    PostRoundDecision::Notice(notices.join(NOTICE_SEPARATOR))
}

fn parsed_search_query(call: &CandidateCall<'_>, now: DateTime<Utc>) -> Option<ParsedQuery> {
    if call.tool != SEARCH_MESSAGES_NAME {
        return None;
    }
    let arguments: SearchMessagesArgs = serde_json::from_value(call.input.json.clone()).ok()?;
    query::parse(&arguments.query, now).ok()
}
