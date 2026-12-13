use super::{BatchResult, HarnessHook, Observation, PostRoundDecision};

pub const ZERO_RESULT_STREAK_LIMIT: usize = 3;

#[derive(Default)]
pub struct ZeroResultStreakHook {
    empty_queries_in_a_row: Vec<String>,
}

impl HarnessHook for ZeroResultStreakHook {
    fn after_round(&mut self, batch: &mut [BatchResult]) -> PostRoundDecision {
        for result in batch.iter() {
            self.observe(&result.observation);
        }
        if self.empty_queries_in_a_row.len() < ZERO_RESULT_STREAK_LIMIT {
            return PostRoundDecision::Continue;
        }
        PostRoundDecision::Answer
    }
}

impl ZeroResultStreakHook {
    fn observe(&mut self, observation: &Observation) {
        let Observation::Page(page) = observation else {
            return;
        };
        if page.total > 0 {
            self.empty_queries_in_a_row.clear();
            return;
        }
        let query = &page.arguments.query;
        if !self.empty_queries_in_a_row.contains(query) {
            self.empty_queries_in_a_row.push(query.clone());
        }
    }
}
