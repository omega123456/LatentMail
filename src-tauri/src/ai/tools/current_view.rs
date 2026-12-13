use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::storage::{Message, MessageRepository, Thread, ThreadRepository};

use super::{
    parse_json_args,
    rendering::{
        collect_page_entries, display_sender, display_subject, format_datetime, message_identity,
        render_fitted_page, rows_preview, FittedPage, PageEntry, PageItems,
    },
    tool_schema, CanonicalInput, DisplayedReferences, Tool, ToolContext, ToolDisplay, ToolFailure,
    ToolFuture, ToolOutcome,
};

pub const CURRENT_VIEW_NAME: &str = "current_view";
const OPEN_THREAD_LINE_SEPARATOR: &str = "\n";

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CurrentViewArgs {}

pub struct CurrentViewTool;

impl<R: Runtime> Tool<R> for CurrentViewTool {
    fn name(&self) -> &'static str {
        CURRENT_VIEW_NAME
    }

    fn description(&self) -> &'static str {
        "Show the email conversation the user currently has open."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<CurrentViewArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: CurrentViewArgs = parse_json_args(CURRENT_VIEW_NAME, raw_arguments, "{}")?;
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(
        &self,
        _input: &CanonicalInput,
        context: &ToolContext<R>,
    ) -> Option<String> {
        let thread_id = context.open_thread_id.as_deref()?;
        let connection = context.storage.connection().ok()?;
        let thread = ThreadRepository::get(&connection, &context.account_id, thread_id)
            .ok()
            .flatten()?;
        Some(display_subject(&thread.subject))
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        _input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        Box::pin(async move { execute_current_view(context).await })
    }
}

async fn execute_current_view<R: Runtime>(context: &ToolContext<R>) -> ToolOutcome {
    let Some(thread_id) = context.open_thread_id.clone() else {
        return no_open_conversation();
    };
    let account_id = context.account_id.clone();
    let loaded = context
        .storage
        .run(move |connection| {
            let thread = ThreadRepository::get(connection, &account_id, &thread_id)?;
            let messages = MessageRepository::list_by_thread(connection, &account_id, &thread_id)?;
            Ok((thread, messages))
        })
        .await;
    let (thread, messages) = match loaded {
        Ok(data) => data,
        Err(error) => return ToolOutcome::failed(ToolFailure::storage(error), None),
    };
    if messages.is_empty() {
        return no_open_conversation();
    }
    render_open_thread(context, thread.as_ref(), &messages)
}

fn render_open_thread<R: Runtime>(
    context: &ToolContext<R>,
    thread: Option<&Thread>,
    messages: &[Message],
) -> ToolOutcome {
    let subject = resolve_subject(thread, messages);
    let participants = resolve_participants(thread, messages);
    let collected = match collect_page_entries(
        &context.references,
        PageItems {
            items: messages,
            identify: message_identity,
        },
        open_thread_row,
    ) {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, Some(subject)),
    };
    let heading = [
        "Open conversation".to_owned(),
        format!("Subject: {subject}"),
        format!("People: {participants}"),
        format!("Messages ({}):", messages.len()),
    ]
    .join(OPEN_THREAD_LINE_SEPARATOR);
    let content = render_fitted_page(FittedPage {
        heading: heading,
        entries: collected.entries,
        footer: None,
        separator: OPEN_THREAD_LINE_SEPARATOR,
        char_cap: context.result_char_cap,
    });
    let (preview, more_count) = rows_preview(&collected.preview_rows, messages.len());
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: Some(subject),
            count: Some(messages.len()),
            preview: preview,
            more_count: more_count,
            references: collected.references,
            error: None,
            catalogue: None,
        },
    )
}

fn open_thread_row(reference: usize, message: &Message) -> PageEntry {
    PageEntry {
        text: format!(
            "[{reference}] {} | From: {} | Subject: {}",
            format_datetime(message.sent_at),
            display_sender(&message.sender),
            display_subject(&message.subject)
        ),
        shortened_notice: None,
    }
}

fn resolve_subject(thread: Option<&Thread>, messages: &[Message]) -> String {
    if let Some(entry) = thread {
        return display_subject(&entry.subject);
    }
    display_subject(
        messages
            .last()
            .map(|msg| msg.subject.as_str())
            .unwrap_or_default(),
    )
}

fn resolve_participants(thread: Option<&Thread>, messages: &[Message]) -> String {
    if let Some(value) = thread
        .map(|entry| entry.participants.trim())
        .filter(|value| !value.is_empty())
    {
        return value.to_owned();
    }
    collect_participants(messages)
}

fn no_open_conversation() -> ToolOutcome {
    ToolOutcome::done(
        "No email or conversation is currently open.".to_owned(),
        ToolDisplay {
            target: None,
            count: Some(0),
            preview: vec!["No email is open.".to_owned()],
            more_count: 0,
            references: DisplayedReferences::default(),
            error: None,
            catalogue: None,
        },
    )
}

fn collect_participants(messages: &[Message]) -> String {
    let mut unique = Vec::new();
    for message in messages {
        let sender = display_sender(&message.sender);
        if !unique.iter().any(|existing| existing == &sender) {
            unique.push(sender);
        }
    }
    unique.join(", ")
}
