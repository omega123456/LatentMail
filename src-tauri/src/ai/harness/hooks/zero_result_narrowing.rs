use chrono::{DateTime, Utc};

use crate::search::query::{self, ParsedQuery};

use super::{
    parsed_search_query, BatchResult, CandidateCall, HarnessHook, Observation, PostRoundDecision,
    PreToolContext, PreToolDecision,
};

#[derive(Default)]
pub struct ZeroResultNarrowingHook {
    empty_queries: Vec<String>,
}

impl HarnessHook for ZeroResultNarrowingHook {
    fn before_call(&self, call: &CandidateCall<'_>, context: &PreToolContext<'_>) -> PreToolDecision {
        let Some(candidate) = parsed_search_query(call, context.now) else {
            return PreToolDecision::Allow;
        };
        let narrowed = self
            .empty_queries
            .iter()
            .find(|earlier| narrows_query(&candidate, earlier, context.now));
        let Some(earlier) = narrowed else {
            return PreToolDecision::Allow;
        };
        PreToolDecision::Deny(narrowing_message(earlier))
    }

    fn after_round(&mut self, batch: &mut [BatchResult]) -> PostRoundDecision {
        for result in batch.iter() {
            self.remember_if_empty(&result.observation);
        }
        PostRoundDecision::Continue
    }
}

impl ZeroResultNarrowingHook {
    fn remember_if_empty(&mut self, observation: &Observation) {
        let Observation::Page(page) = observation else {
            return;
        };
        let query = &page.arguments.query;
        let is_new_empty_query = page.total == 0 && !self.empty_queries.contains(query);
        if is_new_empty_query {
            self.empty_queries.push(query.clone());
        }
    }
}

fn narrows_query(candidate: &ParsedQuery, earlier_query: &str, now: DateTime<Utc>) -> bool {
    query::parse(earlier_query, now).is_ok_and(|earlier| candidate.narrows(&earlier))
}

fn narrowing_message(earlier_query: &str) -> String {
    let quoted = serde_json::Value::from(earlier_query);
    format!(
        "The search {quoted} found 0 emails. This search keeps all of its conditions, so it can only find fewer. Drop a condition, try another word, or tell the user you found nothing."
    )
}
