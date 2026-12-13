use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::{
    attachments::{
        self,
        pdf_text::{self, PdfExtractOptions, PdfTextError, PDF_OUTPUT_CAP_MULTIPLIER},
        AttachmentKey,
    },
    ipc::AppServices,
    storage::{Attachment, AttachmentRepository},
};

use super::{
    decode_canonical_input, invalid_arguments_error, parse_json_args,
    rendering::{
        bare_reference_target, format_bytes, html_to_text, page_text_slice, resolve_reference,
        text_preview_lines, TextPageRequest,
    },
    tool_schema, CanonicalInput, DisplayedReferences, Tool, ToolContext, ToolDisplay, ToolFailure,
    ToolFuture, ToolOutcome, ATTACHMENT_DOWNLOAD_FAILURE_MESSAGE,
};

pub const READ_ATTACHMENT_NAME: &str = "read_attachment";
const FOOTER_RESERVE_CHARS: usize = 220;
const MIN_SLICE_CHARS: usize = 200;
const EXAMPLE: &str = r#"{"ref":1,"attachment":1,"offset":0}"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttachmentKind {
    Text,
    Html,
    Calendar,
    Email,
    Pdf,
}

const MIME_KIND_TABLE: &[(&str, AttachmentKind)] = &[
    ("text/plain", AttachmentKind::Text),
    ("text/csv", AttachmentKind::Text),
    ("text/markdown", AttachmentKind::Text),
    ("text/x-markdown", AttachmentKind::Text),
    ("text/tab-separated-values", AttachmentKind::Text),
    ("text/xml", AttachmentKind::Text),
    ("application/json", AttachmentKind::Text),
    ("application/ld+json", AttachmentKind::Text),
    ("application/xml", AttachmentKind::Text),
    ("application/csv", AttachmentKind::Text),
    ("text/html", AttachmentKind::Html),
    ("application/xhtml+xml", AttachmentKind::Html),
    ("text/calendar", AttachmentKind::Calendar),
    ("application/ics", AttachmentKind::Calendar),
    ("message/rfc822", AttachmentKind::Email),
    ("application/pdf", AttachmentKind::Pdf),
];

const EXTENSION_KIND_TABLE: &[(&str, AttachmentKind)] = &[
    ("txt", AttachmentKind::Text),
    ("csv", AttachmentKind::Text),
    ("tsv", AttachmentKind::Text),
    ("json", AttachmentKind::Text),
    ("md", AttachmentKind::Text),
    ("markdown", AttachmentKind::Text),
    ("log", AttachmentKind::Text),
    ("xml", AttachmentKind::Text),
    ("yaml", AttachmentKind::Text),
    ("yml", AttachmentKind::Text),
    ("htm", AttachmentKind::Html),
    ("html", AttachmentKind::Html),
    ("ics", AttachmentKind::Calendar),
    ("eml", AttachmentKind::Email),
    ("pdf", AttachmentKind::Pdf),
];

const UNREADABLE_MIME_LABELS: &[(&str, &str)] = &[
    ("application/zip", "a ZIP archive"),
    ("application/x-zip-compressed", "a ZIP archive"),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "a Word document",
    ),
    ("application/msword", "a Word document"),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "an Excel spreadsheet",
    ),
    ("application/vnd.ms-excel", "an Excel spreadsheet"),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "a PowerPoint presentation",
    ),
];

const UNREADABLE_EXTENSION_LABELS: &[(&str, &str)] = &[
    ("png", "an image"),
    ("jpg", "an image"),
    ("jpeg", "an image"),
    ("gif", "an image"),
    ("webp", "an image"),
    ("bmp", "an image"),
    ("svg", "an image"),
    ("tif", "an image"),
    ("tiff", "an image"),
    ("heic", "an image"),
    ("zip", "a ZIP archive"),
    ("gz", "an archive"),
    ("tar", "an archive"),
    ("7z", "an archive"),
    ("rar", "an archive"),
    ("doc", "a Word document"),
    ("docx", "a Word document"),
    ("xls", "an Excel spreadsheet"),
    ("xlsx", "an Excel spreadsheet"),
    ("ppt", "a PowerPoint presentation"),
    ("pptx", "a PowerPoint presentation"),
];

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadAttachmentArgs {
    #[serde(rename = "ref")]
    #[schemars(description = "The email's reference number from an earlier tool result.")]
    pub reference: usize,
    #[schemars(description = "1-based attachment number from read_message.")]
    pub attachment: usize,
    #[schemars(description = "Character offset to continue reading a long file. Defaults to 0.")]
    #[serde(default)]
    pub offset: usize,
}

pub struct ReadAttachmentTool;

impl<R: Runtime> Tool<R> for ReadAttachmentTool {
    fn name(&self) -> &'static str {
        READ_ATTACHMENT_NAME
    }

    fn description(&self) -> &'static str {
        "Read text from a supported email attachment (text, CSV, JSON, Markdown, HTML, ICS, EML or PDF)."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<ReadAttachmentArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: ReadAttachmentArgs =
            parse_json_args(READ_ATTACHMENT_NAME, raw_arguments, EXAMPLE)?;
        if parsed.reference == 0 {
            return Err(invalid_arguments_error(
                READ_ATTACHMENT_NAME,
                "ref must be a positive number starting at 1",
                EXAMPLE,
            ));
        }
        if parsed.attachment == 0 {
            return Err(invalid_arguments_error(
                READ_ATTACHMENT_NAME,
                "attachment must be a positive number starting at 1",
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
        let attachment_number = input.json.get("attachment").and_then(Value::as_u64)? as usize;
        let entry = context.references.get(reference).ok().flatten()?;
        let connection = context.storage.connection().ok()?;
        let attachments =
            AttachmentRepository::for_message(&connection, &context.account_id, &entry.message_id)
                .ok()?;
        let selected = attachment_number
            .checked_sub(1)
            .and_then(|index| attachments.get(index))?;
        Some(selected.filename.clone())
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        Box::pin(async move { execute_read_attachment(context, input).await })
    }
}

struct ResolvedAttachment {
    reference: usize,
    message_id: String,
    attachment_number: usize,
    offset: usize,
    record: Attachment,
    kind: AttachmentKind,
}

enum ExtractionOutcome {
    Text(String),
    NoExtractableText,
    Failed(ToolFailure),
}

async fn execute_read_attachment<R: Runtime>(
    context: &ToolContext<R>,
    input: &CanonicalInput,
) -> ToolOutcome {
    let args: ReadAttachmentArgs =
        match decode_canonical_input(READ_ATTACHMENT_NAME, input, EXAMPLE) {
            Ok(value) => value,
            Err(failure) => return ToolOutcome::failed(failure, None),
        };
    let resolved = match resolve_attachment_record(context, &args).await {
        Ok(value) => value,
        Err(outcome) => return outcome,
    };
    let target = Some(resolved.record.filename.clone());
    match fetch_and_extract_attachment(context, &resolved).await {
        ExtractionOutcome::Text(text) => {
            render_attachment_text(context.result_char_cap, &resolved, &text)
        }
        ExtractionOutcome::NoExtractableText => render_no_extractable_text(&resolved),
        ExtractionOutcome::Failed(failure) => ToolOutcome::failed(failure, target),
    }
}

async fn resolve_attachment_record<R: Runtime>(
    context: &ToolContext<R>,
    args: &ReadAttachmentArgs,
) -> Result<ResolvedAttachment, ToolOutcome> {
    let entry = resolve_reference(&context.references, args.reference, EXAMPLE)
        .map_err(|failure| ToolOutcome::failed(failure, bare_reference_target(args.reference)))?;
    let account_id = context.account_id.clone();
    let message_id = entry.message_id.clone();
    let attachments = context
        .storage
        .run(move |connection| AttachmentRepository::for_message(connection, &account_id, &message_id))
        .await
        .map_err(|error| ToolOutcome::failed(ToolFailure::storage(error), None))?;
    if attachments.is_empty() {
        return Err(ToolOutcome::failed(
            ToolFailure::public(format!("Email [{}] has no attachments.", entry.reference)),
            None,
        ));
    }
    let Some(record) = args
        .attachment
        .checked_sub(1)
        .and_then(|index| attachments.get(index))
        .cloned()
    else {
        return Err(ToolOutcome::failed(
            ToolFailure::public(invalid_arguments_error(
                READ_ATTACHMENT_NAME,
                &format!(
                    "attachment {} does not exist on email [{}] (it has {} attachments)",
                    args.attachment,
                    entry.reference,
                    attachments.len()
                ),
                &format!(r#"{{"ref":{},"attachment":1}}"#, entry.reference),
            )),
            None,
        ));
    };
    let Some(kind) = classify_attachment(&record.mime_type, &record.filename) else {
        let filename = record.filename.clone();
        return Err(ToolOutcome::failed(
            ToolFailure::public(unsupported_type_message(&record)),
            Some(filename),
        ));
    };
    Ok(ResolvedAttachment {
        reference: entry.reference,
        message_id: entry.message_id,
        attachment_number: args.attachment,
        offset: args.offset,
        record: record,
        kind: kind,
    })
}

async fn fetch_and_extract_attachment<R: Runtime>(
    context: &ToolContext<R>,
    resolved: &ResolvedAttachment,
) -> ExtractionOutcome {
    let cached = match attachments::ensure_cached(
        &AppServices::new(&context.app),
        &AttachmentKey {
            account_id: context.account_id.clone(),
            message_id: resolved.message_id.clone(),
            attachment_id: resolved.record.attachment_id.clone(),
        },
    )
    .await
    {
        Ok(value) => value,
        Err(error) => return attachment_download_failure(error),
    };
    let bytes = match attachments::read_cached_bytes(cached).await {
        Ok(value) => value,
        Err(error) => return attachment_download_failure(error),
    };
    match resolved.kind {
        AttachmentKind::Text | AttachmentKind::Calendar | AttachmentKind::Email => {
            ExtractionOutcome::Text(attachments::decode_text(&bytes))
        }
        AttachmentKind::Html => {
            ExtractionOutcome::Text(html_to_text(&attachments::decode_text(&bytes)))
        }
        AttachmentKind::Pdf => extract_pdf_outcome(context, &resolved.record.filename, bytes).await,
    }
}

async fn extract_pdf_outcome<R: Runtime>(
    context: &ToolContext<R>,
    filename: &str,
    bytes: Vec<u8>,
) -> ExtractionOutcome {
    let options = PdfExtractOptions {
        timeout: context.pdf_timeout,
        max_chars: context
            .result_char_cap
            .saturating_mul(PDF_OUTPUT_CAP_MULTIPLIER),
    };
    match pdf_text::extract_text(bytes, options).await {
        Ok(text) => ExtractionOutcome::Text(text),
        Err(PdfTextError::NoExtractableText) => ExtractionOutcome::NoExtractableText,
        Err(PdfTextError::Failed) => ExtractionOutcome::Failed(ToolFailure::public(format!(
            "Attachment \"{filename}\": {}",
            PdfTextError::Failed
        ))),
    }
}

fn attachment_download_failure(diagnostic: String) -> ExtractionOutcome {
    ExtractionOutcome::Failed(ToolFailure::internal(
        ATTACHMENT_DOWNLOAD_FAILURE_MESSAGE,
        diagnostic,
    ))
}

fn attachment_header(resolved: &ResolvedAttachment) -> String {
    format!(
        "Attachment {} of [{}]: {} ({}, {})",
        resolved.attachment_number,
        resolved.reference,
        resolved.record.filename,
        resolved.record.mime_type,
        format_bytes(resolved.record.size)
    )
}

fn render_no_extractable_text(resolved: &ResolvedAttachment) -> ToolOutcome {
    let content = format!(
        "{}\n\n{}",
        attachment_header(resolved),
        PdfTextError::NoExtractableText
    );
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: Some(resolved.record.filename.clone()),
            count: None,
            preview: vec![PdfTextError::NoExtractableText.to_string()],
            more_count: 0,
            references: DisplayedReferences::existing(resolved.reference),
            error: None,
            catalogue: None,
        },
    )
}

fn render_attachment_text(
    result_char_cap: usize,
    resolved: &ResolvedAttachment,
    extracted: &str,
) -> ToolOutcome {
    let header = attachment_header(resolved);
    let target = Some(resolved.record.filename.clone());
    let budget = result_char_cap
        .saturating_sub(header.chars().count() + FOOTER_RESERVE_CHARS)
        .max(MIN_SLICE_CHARS);
    let reference = resolved.reference;
    let attachment_number = resolved.attachment_number;
    let paged = match page_text_slice(
        TextPageRequest {
            text: extracted,
            offset: resolved.offset,
            chunk_budget: budget,
            end_label: "attachment",
        },
        |next| {
            format!(
                "Call read_attachment with ref {reference}, attachment {attachment_number}, and offset {next} to continue."
            )
        },
    ) {
        Ok(value) => value,
        Err(problem) => {
            return ToolOutcome::failed(
                ToolFailure::public(invalid_arguments_error(
                    READ_ATTACHMENT_NAME,
                    &problem,
                    EXAMPLE,
                )),
                target,
            );
        }
    };
    let (preview, more_count) = text_preview_lines(&paged.slice);
    let content = format!("{header}\n\n{}\n\n{}", paged.slice, paged.footer);
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: target,
            count: None,
            preview: preview,
            more_count: more_count,
            references: DisplayedReferences::existing(reference),
            error: None,
            catalogue: None,
        },
    )
}

fn classify_attachment(mime_type: &str, filename: &str) -> Option<AttachmentKind> {
    let base_mime = normalize_mime(mime_type);
    if let Some((_, kind)) = MIME_KIND_TABLE
        .iter()
        .find(|(candidate, _)| *candidate == base_mime.as_str())
    {
        return Some(*kind);
    }
    let extension = file_extension(filename)?;
    EXTENSION_KIND_TABLE
        .iter()
        .find(|(candidate, _)| *candidate == extension.as_str())
        .map(|(_, kind)| *kind)
}

fn normalize_mime(mime_type: &str) -> String {
    mime_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn file_extension(filename: &str) -> Option<String> {
    let (_, ext) = filename.rsplit_once('.')?;
    let trimmed = ext.trim().to_ascii_lowercase();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn describe_unreadable_type(mime_type: &str, filename: &str) -> String {
    let base_mime = normalize_mime(mime_type);
    if base_mime.starts_with("image/") {
        return "an image".to_owned();
    }
    if let Some((_, label)) = UNREADABLE_MIME_LABELS
        .iter()
        .find(|(candidate, _)| *candidate == base_mime.as_str())
    {
        return (*label).to_owned();
    }
    if let Some(ext) = file_extension(filename) {
        if let Some((_, label)) = UNREADABLE_EXTENSION_LABELS
            .iter()
            .find(|(candidate, _)| *candidate == ext.as_str())
        {
            return (*label).to_owned();
        }
    }
    if !base_mime.is_empty() {
        return base_mime;
    }
    "an unsupported file type".to_owned()
}

fn unsupported_type_message(attachment: &Attachment) -> String {
    let label = describe_unreadable_type(&attachment.mime_type, &attachment.filename);
    format!(
        "Cannot read \"{}\" because this file is {label}. Only text files (TXT, CSV, JSON, Markdown, HTML), calendar invites (.ics), attached emails (.eml) and PDFs can be read.",
        attachment.filename
    )
}
