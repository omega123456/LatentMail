use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::ai::harness::prompt::render_tool_reference;

use super::{
    parse_json_args, tool_schema, CanonicalInput, CatalogueDetail, DisplayedReferences, Tool,
    ToolContext, ToolDisplay, ToolFuture, ToolOutcome, LIST_TOOLS_NAME,
};

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListToolsArgs {}

pub struct ListToolsTool;

impl<R: Runtime> Tool<R> for ListToolsTool {
    fn name(&self) -> &'static str {
        LIST_TOOLS_NAME
    }

    fn description(&self) -> &'static str {
        "Show the reference for every available mailbox tool."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<ListToolsArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: ListToolsArgs = parse_json_args(LIST_TOOLS_NAME, raw_arguments, "{}")?;
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(
        &self,
        _input: &CanonicalInput,
        _context: &ToolContext<R>,
    ) -> Option<String> {
        None
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        _input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        let semantic_available = context.semantic_available;
        let tool_names: Vec<String> = context
            .available_tools
            .iter()
            .filter(|name| name.as_str() != LIST_TOOLS_NAME)
            .cloned()
            .collect();
        Box::pin(async move {
            let reference = render_tool_reference(semantic_available);
            let count = tool_names.len();
            ToolOutcome::done(
                reference,
                ToolDisplay {
                    target: None,
                    count: Some(count),
                    preview: Vec::new(),
                    more_count: 0,
                    references: DisplayedReferences::default(),
                    error: None,
                    catalogue: Some(CatalogueDetail {
                        tool_names: tool_names,
                        added: Vec::new(),
                        removed: Vec::new(),
                        first_run: true,
                    }),
                },
            )
        })
    }
}
