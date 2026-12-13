use chrono::Local;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::ai::harness::prompt::{CurrentContextInput, render_current_context};

use super::{
    CanonicalInput, Tool, ToolContext, ToolDisplay, ToolFuture, ToolOutcome, parse_json_args,
    tool_schema,
};

pub const CURRENT_CONTEXT_NAME: &str = "current_context";

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CurrentContextArgs {}

pub struct CurrentContextTool;

impl<R: Runtime> Tool<R> for CurrentContextTool {
    fn name(&self) -> &'static str {
        CURRENT_CONTEXT_NAME
    }

    fn description(&self) -> &'static str {
        "Show the current date and time, and whether the user has an email open."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<CurrentContextArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: CurrentContextArgs =
            parse_json_args(CURRENT_CONTEXT_NAME, raw_arguments, "{}")?;
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(&self, _input: &CanonicalInput, _context: &ToolContext<R>) -> Option<String> {
        None
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        _input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        let reading = render_current_context(&CurrentContextInput {
            now: Local::now(),
            has_open_email: context.open_thread_id.is_some(),
        });
        Box::pin(async move { ToolOutcome::done(reading, ToolDisplay::default()) })
    }
}
