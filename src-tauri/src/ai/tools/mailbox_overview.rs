use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::{
    storage::{
        AccountMessageOverview, LabelRepository, MessageRepository, ThreadRepository,
        TraversalCursorRepository, TraversalKind,
    },
    sync::{TraversalState, TraversalStatusDto},
};

use super::{
    parse_json_args,
    rendering::{format_date, text_preview_lines},
    semantic_index_usable, tool_schema, CanonicalInput, DisplayedReferences, Tool, ToolContext,
    ToolDisplay, ToolFailure, ToolFuture, ToolOutcome,
};

pub const MAILBOX_OVERVIEW_NAME: &str = "mailbox_overview";

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MailboxOverviewArgs {}

pub struct MailboxOverviewTool;

impl<R: Runtime> Tool<R> for MailboxOverviewTool {
    fn name(&self) -> &'static str {
        MAILBOX_OVERVIEW_NAME
    }

    fn description(&self) -> &'static str {
        "Describe the mailbox totals, date range, download status and semantic search availability."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<MailboxOverviewArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: MailboxOverviewArgs =
            parse_json_args(MAILBOX_OVERVIEW_NAME, raw_arguments, "{}")?;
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
        Box::pin(async move { execute_mailbox_overview(context).await })
    }
}

struct OverviewSnapshot {
    messages: AccountMessageOverview,
    thread_count: i64,
    inbox_unread: i64,
    traversal: TraversalStatusDto,
}

async fn execute_mailbox_overview<R: Runtime>(context: &ToolContext<R>) -> ToolOutcome {
    let snapshot = match load_overview_snapshot(context).await {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, None),
    };
    let semantic_usable = semantic_index_usable(&context.service, &context.account_id)
        .await
        .unwrap_or(context.semantic_available);
    render_overview(&context.account_email, &snapshot, semantic_usable)
}

async fn load_overview_snapshot<R: Runtime>(
    context: &ToolContext<R>,
) -> Result<OverviewSnapshot, ToolFailure> {
    let account_id = context.account_id.clone();
    context
        .storage
        .run(move |connection| {
            let messages = MessageRepository::account_overview(connection, &account_id)?;
            let thread_count = ThreadRepository::count_for_account(connection, &account_id)?;
            let unread_counts = LabelRepository::unread_thread_counts(connection, &account_id)?;
            let inbox_unread = unread_counts.get("INBOX").copied().unwrap_or(0);
            let backfill =
                TraversalCursorRepository::get(connection, &account_id, TraversalKind::Backfill)?;
            let reconciliation = TraversalCursorRepository::get(
                connection,
                &account_id,
                TraversalKind::Reconciliation,
            )?;
            let traversal = TraversalStatusDto::most_recent(account_id, backfill, reconciliation);
            Ok(OverviewSnapshot {
                messages: messages,
                thread_count: thread_count,
                inbox_unread: inbox_unread,
                traversal: traversal,
            })
        })
        .await
        .map_err(ToolFailure::storage)
}

fn render_overview(
    account_email: &str,
    snapshot: &OverviewSnapshot,
    semantic_usable: bool,
) -> ToolOutcome {
    let oldest = snapshot
        .messages
        .oldest_sent_at
        .map(format_date)
        .unwrap_or_else(|| "none".to_owned());
    let newest = snapshot
        .messages
        .newest_sent_at
        .map(format_date)
        .unwrap_or_else(|| "none".to_owned());
    let download_state = traversal_label(snapshot.traversal.state);
    let semantic_state = match semantic_usable {
        true => "available",
        false => "unavailable",
    };
    let content = [
        format!("Account: {account_email}"),
        format!(
            "Emails: {} across {} conversations",
            snapshot.messages.message_count, snapshot.thread_count
        ),
        format!("Inbox unread conversations: {}", snapshot.inbox_unread),
        format!("Date range: {oldest} to {newest}"),
        format!("Mailbox download: {download_state}"),
        format!("Meaning-based search: {semantic_state}"),
    ]
    .join("\n");
    let (preview, more_count) = text_preview_lines(&content);
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: None,
            count: None,
            preview: preview,
            more_count: more_count,
            references: DisplayedReferences::default(),
            error: None,
            catalogue: None,
        },
    )
}

fn traversal_label(state: TraversalState) -> &'static str {
    match state {
        TraversalState::Complete => "complete",
        TraversalState::Backfilling => "in progress (downloading older emails)",
        TraversalState::Reconciling => "in progress (reconciling mailbox)",
        TraversalState::NotStarted => "not finished (initial download has not completed)",
    }
}
