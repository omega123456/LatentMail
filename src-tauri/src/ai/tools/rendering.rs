use chrono::DateTime;

use crate::{
    ai::harness::references::{MessageIdentity, ReferenceEntry, ReferenceStore},
    date_formats::ISO_DATE,
    storage::{addresses, Label, Message},
};

use super::{truncate_chars, DisplayedReferences, ToolFailure};

const DATETIME_UTC_FORMAT: &str = "%Y-%m-%d %H:%M UTC";
const MAX_PREVIEW_LINES: usize = 3;
const MAX_PREVIEW_LINE_CHARS: usize = 160;
const KILOBYTE: f64 = 1024.0;
const MEGABYTE: f64 = 1024.0 * 1024.0;

const SHORTENED_NOTICE_SEPARATOR: &str = "\n";

pub struct PageEntry {
    pub text: String,
    pub shortened_notice: Option<String>,
}

pub struct PageItems<'a, Item> {
    pub items: &'a [Item],
    pub identify: fn(&Item) -> MessageIdentity,
}

pub struct CollectedPageEntries {
    pub references: DisplayedReferences,
    pub preview_rows: Vec<String>,
    pub entries: Vec<PageEntry>,
}

pub struct FittedPage<'a> {
    pub heading: String,
    pub entries: Vec<PageEntry>,
    pub footer: Option<String>,
    pub separator: &'a str,
    pub char_cap: usize,
}

pub struct PagedText {
    pub slice: String,
    pub footer: String,
}

pub struct PreviewRowInput<'a> {
    pub reference: usize,
    pub sent_at: i64,
    pub sender: &'a str,
    pub subject: &'a str,
}

pub struct TextPageRequest<'a> {
    pub text: &'a str,
    pub offset: usize,
    pub chunk_budget: usize,
    pub end_label: &'a str,
}

pub fn format_date(sent_at: i64) -> String {
    DateTime::from_timestamp(sent_at, 0)
        .map(|dt| dt.format(ISO_DATE).to_string())
        .unwrap_or_else(|| "unknown-date".to_owned())
}

pub fn format_datetime(sent_at: i64) -> String {
    DateTime::from_timestamp(sent_at, 0)
        .map(|dt| dt.format(DATETIME_UTC_FORMAT).to_string())
        .unwrap_or_else(|| "unknown-date".to_owned())
}

pub fn display_subject(subject: &str) -> String {
    let trimmed = subject.trim();
    if trimmed.is_empty() {
        return "(no subject)".to_owned();
    }
    trimmed.to_owned()
}

pub fn display_sender(sender: &str) -> String {
    let trimmed = sender.trim();
    if trimmed.is_empty() {
        return "(unknown sender)".to_owned();
    }
    trimmed.to_owned()
}

pub fn short_sender(sender: &str) -> String {
    addresses::parse_address(sender)
        .map(|identity| identity.display)
        .unwrap_or_else(|| display_sender(sender))
}

pub fn html_to_text(html: &str) -> String {
    html2text::from_read(html.as_bytes(), crate::gmail::PLAIN_TEXT_WRAP_COLUMNS)
        .unwrap_or_else(|_| html.to_owned())
}

pub fn extract_stored_body(message: &Message) -> String {
    if let Some(plain) = message
        .plain_body
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        return plain.to_owned();
    }
    if let Some(html) = message
        .html_body
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        return html_to_text(html);
    }
    if let Some(truncated) = message
        .truncated_body
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        return truncated.to_owned();
    }
    message.snippet.clone()
}

pub fn message_identity(message: &Message) -> MessageIdentity {
    MessageIdentity {
        message_id: message.id.clone(),
        thread_id: message.thread_id.clone(),
        sender: message.sender.clone(),
        subject: message.subject.clone(),
        sent_at: message.sent_at,
    }
}

pub fn assign_reference(
    store: &ReferenceStore,
    identity: MessageIdentity,
    displayed: &mut DisplayedReferences,
) -> Result<usize, ToolFailure> {
    let assigned = store
        .assign(identity)
        .map_err(ToolFailure::reference_table)?;
    displayed.record(assigned);
    Ok(assigned.reference)
}

pub fn collect_page_entries<Item>(
    store: &ReferenceStore,
    source: PageItems<'_, Item>,
    render_entry: impl Fn(usize, &Item) -> PageEntry,
) -> Result<CollectedPageEntries, ToolFailure> {
    let mut collected = CollectedPageEntries {
        references: DisplayedReferences::default(),
        preview_rows: Vec::with_capacity(source.items.len()),
        entries: Vec::with_capacity(source.items.len()),
    };
    for item in source.items {
        let identity = (source.identify)(item);
        let preview_identity = identity.clone();
        let reference = assign_reference(store, identity, &mut collected.references)?;
        collected
            .preview_rows
            .push(message_preview_row(PreviewRowInput {
                reference: reference,
                sent_at: preview_identity.sent_at,
                sender: &preview_identity.sender,
                subject: &preview_identity.subject,
            }));
        collected.entries.push(render_entry(reference, item));
    }
    Ok(collected)
}

pub fn message_preview_row(input: PreviewRowInput<'_>) -> String {
    format!(
        "[{}] {} · {} · {}",
        input.reference,
        format_date(input.sent_at),
        short_sender(input.sender),
        display_subject(input.subject)
    )
}

pub fn rows_preview(rows: &[String], total: usize) -> (Vec<String>, usize) {
    let preview: Vec<String> = rows
        .iter()
        .take(MAX_PREVIEW_LINES)
        .map(|line| truncate_chars(line, MAX_PREVIEW_LINE_CHARS))
        .collect();
    let more_count = total.saturating_sub(preview.len());
    (preview, more_count)
}

pub fn text_preview_lines(text: &str) -> (Vec<String>, usize) {
    let lines: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| truncate_chars(line, MAX_PREVIEW_LINE_CHARS))
        .collect();
    let total = lines.len();
    let preview: Vec<String> = lines.into_iter().take(MAX_PREVIEW_LINES).collect();
    let more_count = total.saturating_sub(preview.len());
    (preview, more_count)
}

pub fn format_bytes(size: i64) -> String {
    if size <= 0 {
        return "0 B".to_owned();
    }
    let bytes = size as f64;
    if bytes >= MEGABYTE {
        return format!("{:.1} MB", bytes / MEGABYTE);
    }
    if bytes >= KILOBYTE {
        return format!("{:.1} KB", bytes / KILOBYTE);
    }
    format!("{size} B")
}

pub fn resolve_label<'a>(labels: &'a [Label], raw: &str) -> Option<&'a Label> {
    let candidate = raw.trim();
    if candidate.is_empty() {
        return None;
    }
    if let Some(found) = labels
        .iter()
        .find(|label| label.id.eq_ignore_ascii_case(candidate))
    {
        return Some(found);
    }
    if let Some(found) = labels
        .iter()
        .find(|label| label.name.eq_ignore_ascii_case(candidate))
    {
        return Some(found);
    }
    if candidate.eq_ignore_ascii_case("drafts") {
        return labels
            .iter()
            .find(|label| label.id.eq_ignore_ascii_case("DRAFT"));
    }
    None
}

pub fn unknown_label_error(raw: &str, example: &str) -> String {
    format!(
        "Unknown label \"{raw}\". Call list_labels to see the available label names. Example: {example}"
    )
}

pub fn resolve_reference(
    store: &ReferenceStore,
    reference: usize,
    example: &str,
) -> Result<ReferenceEntry, ToolFailure> {
    let lookup = store.get(reference).map_err(ToolFailure::reference_table)?;
    lookup.ok_or_else(|| ToolFailure::public(unknown_reference_error(reference, example)))
}

pub fn bare_reference_target(reference: usize) -> Option<String> {
    Some(format!("[{reference}]"))
}

pub fn unknown_reference_error(reference: usize, example: &str) -> String {
    format!(
        "Unknown email reference [{reference}]. Use a reference number from an earlier tool result, or search for the email first. Example: {example}"
    )
}

pub fn page_text_slice(
    request: TextPageRequest<'_>,
    continue_hint: impl FnOnce(usize) -> String,
) -> Result<PagedText, String> {
    let total_chars = request.text.chars().count();
    if request.offset > 0 && request.offset >= total_chars {
        return Err(format!(
            "offset {} is past the end of the text ({total_chars} characters)",
            request.offset
        ));
    }
    if total_chars == 0 {
        return Ok(PagedText {
            slice: String::new(),
            footer: format!("[End of {}. (0 characters)]", request.end_label),
        });
    }
    let budget = request.chunk_budget.max(1);
    let end = request.offset.saturating_add(budget).min(total_chars);
    let slice = slice_chars(request.text, request.offset, end).to_owned();
    if end < total_chars {
        let remaining = total_chars - end;
        return Ok(PagedText {
            slice: slice,
            footer: format!(
                "[Showing characters {}..{end} of {total_chars}. {remaining} characters remain. {}]",
                request.offset,
                continue_hint(end)
            ),
        });
    }
    Ok(PagedText {
        slice: slice,
        footer: format!("[End of {}. ({total_chars} characters)]", request.end_label),
    })
}

pub fn read_message_notice(reference: usize) -> String {
    format!("[Shortened. Call read_message with ref {reference} to read this email in full.]")
}

pub fn render_fitted_page(page: FittedPage<'_>) -> String {
    let entry_allowance = fitted_entry_allowance(&page);
    let mut blocks = vec![page.heading];
    for entry in page.entries {
        blocks.push(fit_entry(entry, entry_allowance));
    }
    blocks.extend(page.footer);
    blocks.join(page.separator)
}

fn fitted_entry_allowance(page: &FittedPage<'_>) -> usize {
    let fixed_blocks: Vec<&str> = std::iter::once(page.heading.as_str())
        .chain(page.footer.as_deref())
        .collect();
    let block_count = fixed_blocks.len() + page.entries.len();
    let separator_chars = page.separator.chars().count() * (block_count - 1);
    let fixed_chars: usize = fixed_blocks.iter().map(|block| block.chars().count()).sum();
    let entries_budget = page.char_cap.saturating_sub(fixed_chars + separator_chars);
    entries_budget / page.entries.len().max(1)
}

fn fit_entry(entry: PageEntry, allowance: usize) -> String {
    if entry.text.chars().count() <= allowance {
        return entry.text;
    }
    let Some(notice) = entry.shortened_notice else {
        return truncate_chars(&entry.text, allowance);
    };
    let suffix = format!("{SHORTENED_NOTICE_SEPARATOR}{notice}");
    let kept_chars = allowance.saturating_sub(suffix.chars().count());
    format!("{}{suffix}", truncate_chars(&entry.text, kept_chars))
}

pub fn slice_chars(text: &str, start: usize, end: usize) -> &str {
    if start >= end {
        return "";
    }
    let mut start_byte = text.len();
    let mut end_byte = text.len();
    for (index, (byte_offset, _)) in text.char_indices().enumerate() {
        if index == start {
            start_byte = byte_offset;
        }
        if index == end {
            end_byte = byte_offset;
            break;
        }
    }
    if start_byte >= end_byte {
        return "";
    }
    &text[start_byte..end_byte]
}
