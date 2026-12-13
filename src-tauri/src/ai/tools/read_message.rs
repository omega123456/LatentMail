use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::{
    ipc::{AccountMessageRequest, AppServices},
    storage::{
        Attachment, AttachmentRepository, HtmlPresence, LabelRepository, Message,
        MessageRepository, RecipientRoles,
    },
    sync::commands::run_fetch_message_body,
};

use super::{
    decode_canonical_input, invalid_arguments_error, parse_json_args,
    rendering::{
        bare_reference_target, display_sender, display_subject, extract_stored_body, format_bytes,
        format_datetime, page_text_slice, resolve_reference, text_preview_lines, TextPageRequest,
    },
    tool_schema, CanonicalInput, DisplayedReferences, Tool, ToolContext, ToolDisplay, ToolFailure,
    ToolFuture, ToolOutcome, BODY_DOWNLOAD_FAILURE_MESSAGE,
};

pub const READ_MESSAGE_NAME: &str = "read_message";
const FOOTER_RESERVE_CHARS: usize = 200;
const MIN_BODY_SLICE_CHARS: usize = 200;
const EXAMPLE: &str = r#"{"ref":1,"offset":0}"#;
const MESSAGE_NO_LONGER_STORED: &str = "Email is no longer in local storage.";
const PARTIAL_BODY_NOTE: &str = "Note: Could not download full body; showing the stored text.";

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadMessageArgs {
    #[serde(rename = "ref")]
    #[schemars(description = "The email's reference number from an earlier tool result.")]
    pub reference: usize,
    #[schemars(description = "Character offset to continue reading a long email. Defaults to 0.")]
    #[serde(default)]
    pub offset: usize,
}

pub struct ReadMessageTool;

impl<R: Runtime> Tool<R> for ReadMessageTool {
    fn name(&self) -> &'static str {
        READ_MESSAGE_NAME
    }

    fn description(&self) -> &'static str {
        "Read one email's full headers, labels, attachment list and body text by reference number."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<ReadMessageArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: ReadMessageArgs = parse_json_args(READ_MESSAGE_NAME, raw_arguments, EXAMPLE)?;
        if parsed.reference == 0 {
            return Err(invalid_arguments_error(
                READ_MESSAGE_NAME,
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
        Box::pin(async move { execute_read_message(context, input).await })
    }
}

struct StoredMessageDetails {
    message: Message,
    recipient_roles: RecipientRoles,
    label_names: Vec<String>,
    attachments: Vec<Attachment>,
}

struct HydratedMessage {
    details: StoredMessageDetails,
    note: Option<String>,
}

struct MessageRenderInput {
    reference: usize,
    offset: usize,
    target: Option<String>,
    hydrated: HydratedMessage,
}

async fn load_message_details<R: Runtime>(
    context: &ToolContext<R>,
    message_id: &str,
) -> Result<Option<StoredMessageDetails>, ToolFailure> {
    let account_id = context.account_id.clone();
    let id = message_id.to_owned();
    context
        .storage
        .run(move |connection| {
            let Some(message) = MessageRepository::get(connection, &account_id, &id)? else {
                return Ok(None);
            };
            let recipient_roles =
                MessageRepository::recipient_roles(connection, &account_id, &id)?;
            let label_ids = MessageRepository::label_ids(connection, &account_id, &id)?;
            let labels: HashMap<String, String> = LabelRepository::list(connection, &account_id)?
                .into_iter()
                .map(|label| (label.id, label.name))
                .collect();
            let label_names = label_ids
                .into_iter()
                .map(|label_id| labels.get(&label_id).cloned().unwrap_or(label_id))
                .collect();
            let attachments = AttachmentRepository::for_message(connection, &account_id, &id)?;
            Ok(Some(StoredMessageDetails {
                message: message,
                recipient_roles: recipient_roles,
                label_names: label_names,
                attachments: attachments,
            }))
        })
        .await
        .map_err(ToolFailure::storage)
}

async fn execute_read_message<R: Runtime>(
    context: &ToolContext<R>,
    input: &CanonicalInput,
) -> ToolOutcome {
    let args: ReadMessageArgs = match decode_canonical_input(READ_MESSAGE_NAME, input, EXAMPLE) {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, None),
    };
    let entry = match resolve_reference(&context.references, args.reference, EXAMPLE) {
        Ok(found) => found,
        Err(failure) => return ToolOutcome::failed(failure, bare_reference_target(args.reference)),
    };
    let target = Some(format!(
        "[{}] {}",
        entry.reference,
        display_subject(&entry.subject)
    ));
    let hydrated = match hydrate_message_body(context, &entry.message_id).await {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, target),
    };
    render_message_outcome(
        context.result_char_cap,
        MessageRenderInput {
            reference: entry.reference,
            offset: args.offset,
            target: target,
            hydrated: hydrated,
        },
    )
}

async fn hydrate_message_body<R: Runtime>(
    context: &ToolContext<R>,
    message_id: &str,
) -> Result<HydratedMessage, ToolFailure> {
    let mut details = load_message_details(context, message_id)
        .await?
        .ok_or_else(message_no_longer_stored)?;
    let mut note = None;
    let needs_fetch = details.message.body_is_empty()
        && details.message.html_presence != HtmlPresence::TooLarge;
    if needs_fetch {
        let fetched = run_fetch_message_body(
            AppServices::new(&context.app),
            AccountMessageRequest {
                account_id: context.account_id.clone(),
                message_id: message_id.to_owned(),
            },
        )
        .await;
        let reloaded = apply_fetch_result(context, details, fetched).await?;
        details = reloaded.details;
        note = reloaded.note;
    }
    if details.message.html_presence == HtmlPresence::TooLarge && details.message.body_is_empty() {
        note = Some(
            "Note: This email is too large to download in full; showing the stored text."
                .to_owned(),
        );
    }
    Ok(HydratedMessage {
        details: details,
        note: note,
    })
}

async fn apply_fetch_result<R: Runtime>(
    context: &ToolContext<R>,
    details: StoredMessageDetails,
    fetched: Result<(), String>,
) -> Result<HydratedMessage, ToolFailure> {
    match fetched {
        Ok(()) => {
            let refreshed = load_message_details(context, &details.message.id)
                .await?
                .ok_or_else(message_no_longer_stored)?;
            Ok(HydratedMessage {
                details: refreshed,
                note: None,
            })
        }
        Err(error) if details.message.truncated_body.is_none() => {
            Err(ToolFailure::internal(BODY_DOWNLOAD_FAILURE_MESSAGE, error))
        }
        Err(error) => Ok(HydratedMessage {
            details: details,
            note: Some(ToolFailure::internal(PARTIAL_BODY_NOTE, error).into_public_message()),
        }),
    }
}

fn message_no_longer_stored() -> ToolFailure {
    ToolFailure::public(MESSAGE_NO_LONGER_STORED)
}

fn render_message_outcome(result_char_cap: usize, input: MessageRenderInput) -> ToolOutcome {
    let body = extract_stored_body(&input.hydrated.details.message);
    let header = format_header(
        input.reference,
        &input.hydrated.details,
        input.hydrated.note.as_deref(),
    );
    let budget = result_char_cap
        .saturating_sub(header.chars().count() + FOOTER_RESERVE_CHARS)
        .max(MIN_BODY_SLICE_CHARS);
    let reference = input.reference;
    let paged = match page_text_slice(
        TextPageRequest {
            text: &body,
            offset: input.offset,
            chunk_budget: budget,
            end_label: "message",
        },
        |next| format!("Call read_message with ref {reference} and offset {next} to continue."),
    ) {
        Ok(value) => value,
        Err(problem) => {
            return ToolOutcome::failed(
                ToolFailure::public(invalid_arguments_error(
                    READ_MESSAGE_NAME,
                    &problem,
                    EXAMPLE,
                )),
                input.target,
            );
        }
    };
    let (preview, more_count) = text_preview_lines(&paged.slice);
    let content = format!("{header}\n\n{}\n\n{}", paged.slice, paged.footer);
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: input.target,
            count: None,
            preview: preview,
            more_count: more_count,
            references: DisplayedReferences::existing(reference),
            error: None,
            catalogue: None,
        },
    )
}

fn format_header(
    reference: usize,
    details: &StoredMessageDetails,
    note: Option<&str>,
) -> String {
    let to_value = match details.recipient_roles.to.trim().is_empty() {
        true => details.message.recipients.trim(),
        false => details.recipient_roles.to.trim(),
    };
    let to_text = match to_value.is_empty() {
        true => "(none)",
        false => to_value,
    };
    let labels_text = match details.label_names.is_empty() {
        true => "none".to_owned(),
        false => details.label_names.join(", "),
    };
    let mut lines = vec![
        format!("[{reference}] Email"),
        format!("From: {}", display_sender(&details.message.sender)),
        format!("To: {to_text}"),
    ];
    let cc = details.recipient_roles.cc.trim();
    if !cc.is_empty() {
        lines.push(format!("Cc: {cc}"));
    }
    lines.push(format!("Date: {}", format_datetime(details.message.sent_at)));
    lines.push(format!("Subject: {}", display_subject(&details.message.subject)));
    lines.push(format!("Labels: {labels_text}"));
    append_attachment_lines(&details.attachments, &mut lines);
    if let Some(note_line) = note {
        lines.push(note_line.to_owned());
    }
    lines.join("\n")
}

fn append_attachment_lines(attachments: &[Attachment], lines: &mut Vec<String>) {
    if attachments.is_empty() {
        lines.push("Attachments: none".to_owned());
        return;
    }
    lines.push("Attachments:".to_owned());
    for (index, attachment) in attachments.iter().enumerate() {
        lines.push(format!(
            "{}. {} ({}, {})",
            index + 1,
            attachment.filename,
            attachment.mime_type,
            format_bytes(attachment.size)
        ));
    }
}
