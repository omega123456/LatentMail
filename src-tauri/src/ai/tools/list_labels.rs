use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::storage::LabelRepository;

use super::{
    parse_json_args, rendering::rows_preview, tool_schema, CanonicalInput, DisplayedReferences,
    Tool, ToolContext, ToolDisplay, ToolFailure, ToolFuture, ToolOutcome,
};

pub const LIST_LABELS_NAME: &str = "list_labels";

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListLabelsArgs {}

pub struct ListLabelsTool;

impl<R: Runtime> Tool<R> for ListLabelsTool {
    fn name(&self) -> &'static str {
        LIST_LABELS_NAME
    }

    fn description(&self) -> &'static str {
        "List every label and folder with its email count and unread conversation count."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<ListLabelsArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: ListLabelsArgs = parse_json_args(LIST_LABELS_NAME, raw_arguments, "{}")?;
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
        Box::pin(async move { execute_list_labels(context).await })
    }
}

async fn execute_list_labels<R: Runtime>(context: &ToolContext<R>) -> ToolOutcome {
    let account_id = context.account_id.clone();
    let loaded = context
        .storage
        .run(move |connection| {
            let labels = LabelRepository::list(connection, &account_id)?;
            let unread = LabelRepository::unread_thread_counts(connection, &account_id)?;
            Ok((labels, unread))
        })
        .await;
    let (labels, unread) = match loaded {
        Ok(data) => data,
        Err(error) => return ToolOutcome::failed(ToolFailure::storage(error), None),
    };
    if labels.is_empty() {
        return ToolOutcome::done(
            "No labels found.".to_owned(),
            ToolDisplay {
                target: None,
                count: Some(0),
                preview: Vec::new(),
                more_count: 0,
                references: DisplayedReferences::default(),
                error: None,
                catalogue: None,
            },
        );
    }
    let mut lines = vec![format!("Labels ({}):", labels.len())];
    let mut preview_rows = Vec::with_capacity(labels.len());
    for label in &labels {
        let unread_count = unread.get(&label.id).copied().unwrap_or(0);
        lines.push(format!(
            "- {}: {} emails, {} unread conversations",
            label.name, label.message_count, unread_count
        ));
        preview_rows.push(format!(
            "{} · {} emails · {} unread",
            label.name, label.message_count, unread_count
        ));
    }
    let (preview, more_count) = rows_preview(&preview_rows, labels.len());
    ToolOutcome::done(
        lines.join("\n"),
        ToolDisplay {
            target: None,
            count: Some(labels.len()),
            preview: preview,
            more_count: more_count,
            references: DisplayedReferences::default(),
            error: None,
            catalogue: None,
        },
    )
}
