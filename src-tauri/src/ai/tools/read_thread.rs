use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::storage::{Message, MessageRepository, RecipientRoles, ThreadRepository};

use super::{
    decode_canonical_input, invalid_arguments_error, parse_json_args,
    rendering::{
        bare_reference_target, collect_page_entries, display_sender, display_subject,
        extract_stored_body, format_datetime, message_identity, read_message_notice,
        render_fitted_page, resolve_reference, rows_preview, FittedPage, PageEntry, PageItems,
    },
    tool_schema, CanonicalInput, Tool, ToolContext, ToolDisplay, ToolFailure, ToolFuture,
    ToolOutcome,
};

pub const READ_THREAD_NAME: &str = "read_thread";
pub const READ_THREAD_PAGE_SIZE: usize = 10;
const EXAMPLE: &str = r#"{"ref":1,"offset":0}"#;
const THREAD_BLOCK_SEPARATOR: &str = "\n\n";
const CONVERSATION_NO_LONGER_STORED: &str = "Conversation is no longer in local storage.";

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadThreadArgs {
    #[serde(rename = "ref")]
    #[schemars(description = "Reference number of any email in the conversation.")]
    pub reference: usize,
    #[schemars(
        description = "Number of messages to skip from the start of the conversation. Defaults to 0."
    )]
    #[serde(default)]
    pub offset: usize,
}

pub struct ReadThreadTool;

impl<R: Runtime> Tool<R> for ReadThreadTool {
    fn name(&self) -> &'static str {
        READ_THREAD_NAME
    }

    fn description(&self) -> &'static str {
        "Read a whole email conversation from oldest to newest, paged 10 messages at a time."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<ReadThreadArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: ReadThreadArgs = parse_json_args(READ_THREAD_NAME, raw_arguments, EXAMPLE)?;
        if parsed.reference == 0 {
            return Err(invalid_arguments_error(
                READ_THREAD_NAME,
                "ref must be a positive number starting at 1",
                EXAMPLE,
            ));
        }
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(
        &self,
        input: &CanonicalInput,
        context: &ToolContext<R>,
    ) -> Option<String> {
        let reference = input.json.get("ref").and_then(Value::as_u64)? as usize;
        if let Ok(Some(entry)) = context.references.get(reference) {
            return Some(format!(
                "[{}] {}",
                entry.reference,
                display_subject(&entry.subject)
            ));
        }
        Some(format!("[{reference}]"))
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        Box::pin(async move { execute_read_thread(context, input).await })
    }
}

struct ThreadMessageWithRoles {
    message: Message,
    roles: RecipientRoles,
}

struct LoadedThread {
    subject: String,
    total_messages: usize,
    page: Vec<ThreadMessageWithRoles>,
}

struct ThreadRenderInput {
    reference: usize,
    offset: usize,
    thread: LoadedThread,
}

struct ThreadFooterInput {
    reference: usize,
    start_num: usize,
    end_num: usize,
    total_messages: usize,
}

async fn execute_read_thread<R: Runtime>(
    context: &ToolContext<R>,
    input: &CanonicalInput,
) -> ToolOutcome {
    let args: ReadThreadArgs = match decode_canonical_input(READ_THREAD_NAME, input, EXAMPLE) {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, None),
    };
    let entry = match resolve_reference(&context.references, args.reference, EXAMPLE) {
        Ok(found) => found,
        Err(failure) => return ToolOutcome::failed(failure, bare_reference_target(args.reference)),
    };
    let fallback_target = Some(format!(
        "[{}] {}",
        entry.reference,
        display_subject(&entry.subject)
    ));
    let thread = match load_thread_page(context, &entry.thread_id, args.offset).await {
        Ok(Some(value)) => value,
        Ok(None) => {
            return ToolOutcome::failed(
                ToolFailure::public(CONVERSATION_NO_LONGER_STORED),
                fallback_target,
            );
        }
        Err(failure) => return ToolOutcome::failed(failure, fallback_target),
    };
    render_thread_page(
        context,
        ThreadRenderInput {
            reference: entry.reference,
            offset: args.offset,
            thread: thread,
        },
    )
}

async fn load_thread_page<R: Runtime>(
    context: &ToolContext<R>,
    thread_id: &str,
    offset: usize,
) -> Result<Option<LoadedThread>, ToolFailure> {
    let account_id = context.account_id.clone();
    let thread_id = thread_id.to_owned();
    context
        .storage
        .run(move |connection| {
            let thread = ThreadRepository::get(connection, &account_id, &thread_id)?;
            let messages = MessageRepository::list_by_thread(connection, &account_id, &thread_id)?;
            let total_messages = messages.len();
            if total_messages == 0 {
                return Ok(None);
            }
            let subject = thread
                .as_ref()
                .map(|value| display_subject(&value.subject))
                .unwrap_or_else(|| {
                    display_subject(
                        messages
                            .last()
                            .map(|msg| msg.subject.as_str())
                            .unwrap_or_default(),
                    )
                });
            let end = offset
                .saturating_add(READ_THREAD_PAGE_SIZE)
                .min(total_messages);
            let slice = match offset < total_messages {
                true => &messages[offset..end],
                false => &[],
            };
            let mut page = Vec::with_capacity(slice.len());
            for message in slice {
                let roles =
                    MessageRepository::recipient_roles(connection, &account_id, &message.id)?;
                page.push(ThreadMessageWithRoles {
                    message: message.clone(),
                    roles: roles,
                });
            }
            Ok(Some(LoadedThread {
                subject: subject,
                total_messages: total_messages,
                page: page,
            }))
        })
        .await
        .map_err(ToolFailure::storage)
}

fn render_thread_page<R: Runtime>(
    context: &ToolContext<R>,
    input: ThreadRenderInput,
) -> ToolOutcome {
    let target = Some(format!("[{}] {}", input.reference, input.thread.subject));
    if input.offset >= input.thread.total_messages {
        return ToolOutcome::failed(
            ToolFailure::public(invalid_arguments_error(
                READ_THREAD_NAME,
                &format!(
                    "offset {} is past the end of this conversation ({} messages)",
                    input.offset, input.thread.total_messages
                ),
                EXAMPLE,
            )),
            target,
        );
    }
    let start_num = input.offset + 1;
    let end_num = input.offset + input.thread.page.len();
    let collected = match collect_page_entries(
        &context.references,
        PageItems {
            items: &input.thread.page,
            identify: |item| message_identity(&item.message),
        },
        thread_page_entry,
    ) {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, target),
    };
    let content = render_fitted_page(FittedPage {
        heading: format!(
            "Conversation: {} (messages {start_num}-{end_num} of {}, oldest first)",
            input.thread.subject, input.thread.total_messages
        ),
        entries: collected.entries,
        footer: Some(thread_footer(ThreadFooterInput {
            reference: input.reference,
            start_num: start_num,
            end_num: end_num,
            total_messages: input.thread.total_messages,
        })),
        separator: THREAD_BLOCK_SEPARATOR,
        char_cap: context.result_char_cap,
    });
    let (preview, more_count) = rows_preview(&collected.preview_rows, input.thread.total_messages);
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: target,
            count: Some(input.thread.total_messages),
            preview: preview,
            more_count: more_count,
            references: collected.references,
            error: None,
            catalogue: None,
        },
    )
}

fn thread_page_entry(reference: usize, item: &ThreadMessageWithRoles) -> PageEntry {
    PageEntry {
        text: format_thread_message(reference, item),
        shortened_notice: Some(read_message_notice(reference)),
    }
}

fn format_thread_message(reference: usize, item: &ThreadMessageWithRoles) -> String {
    let to_value = match item.roles.to.trim().is_empty() {
        true => item.message.recipients.trim(),
        false => item.roles.to.trim(),
    };
    let to_text = match to_value.is_empty() {
        true => "(none)",
        false => to_value,
    };
    let mut header = vec![
        format!(
            "[{reference}] {} | From: {}",
            format_datetime(item.message.sent_at),
            display_sender(&item.message.sender)
        ),
        format!("To: {to_text}"),
    ];
    let cc = item.roles.cc.trim();
    if !cc.is_empty() {
        header.push(format!("Cc: {cc}"));
    }
    let body = extract_stored_body(&item.message);
    format!("---\n{}\n{body}", header.join("\n"))
}

fn thread_footer(input: ThreadFooterInput) -> String {
    let next_offset = input.end_num;
    if next_offset < input.total_messages {
        return format!(
            "[Showing messages {}-{} of {}. Call read_thread with ref {} and offset {} to continue.]",
            input.start_num,
            input.end_num,
            input.total_messages,
            input.reference,
            next_offset
        );
    }
    format!("[End of conversation ({} messages).]", input.total_messages)
}
