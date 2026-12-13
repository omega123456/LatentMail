use std::collections::HashMap;

use chrono::Utc;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::{
    search::{
        query::{self, ParsedQuery, PredicateKind, MAX_QUERY_LENGTH},
        scope::{self, ScopeFilter, SearchScope},
    },
    storage::{
        Label, LabelRepository, MessageSearchPageQuery, MessageSearchRow, MessageSearchSort,
        SearchCountQuery, SearchMatchSummary, SearchRepository,
    },
};

use super::{
    decode_canonical_input, invalid_arguments_error, parse_json_args,
    rendering::{
        collect_page_entries, display_sender, display_subject, format_date, message_identity,
        read_message_notice, render_fitted_page, resolve_label, rows_preview, unknown_label_error,
        FittedPage, PageEntry, PageItems,
    },
    tool_schema, truncate_chars, CanonicalInput, DisplayedReferences, Tool, ToolContext,
    ToolDisplay, ToolFailure, ToolFuture, ToolOutcome,
};

pub const SEARCH_MESSAGES_NAME: &str = "search_messages";
pub const SEARCH_PAGE_SIZE: usize = 10;
pub const SEARCH_OFFSET_CAP: usize = 500;
const SNIPPET_MAX_CHARS: usize = 200;
const SEARCH_ROW_SEPARATOR: &str = "\n";
const NEWEST_FIRST_LABEL: &str = "newest first";
const OLDEST_FIRST_LABEL: &str = "oldest first";
const EXAMPLE: &str = r#"{"query":"from:anna@example.com invoice","sort":"newest","offset":0}"#;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SearchSort {
    #[default]
    Newest,
    Oldest,
}

impl From<SearchSort> for MessageSearchSort {
    fn from(value: SearchSort) -> Self {
        match value {
            SearchSort::Newest => Self::Newest,
            SearchSort::Oldest => Self::Oldest,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchMessagesArgs {
    #[schemars(description = "Gmail search words. Leave empty to list the newest emails.")]
    #[serde(default)]
    pub query: String,
    #[schemars(description = "Result order: newest or oldest. Defaults to newest.")]
    #[serde(default)]
    pub sort: SearchSort,
    #[schemars(description = "Number of matching emails to skip, from 0 to 500. Defaults to 0.")]
    #[serde(default)]
    pub offset: usize,
}

pub struct SearchMessagesTool;

impl<R: Runtime> Tool<R> for SearchMessagesTool {
    fn name(&self) -> &'static str {
        SEARCH_MESSAGES_NAME
    }

    fn description(&self) -> &'static str {
        "Find emails with Gmail search words, sorted newest or oldest first."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<SearchMessagesArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let mut parsed: SearchMessagesArgs =
            parse_json_args(SEARCH_MESSAGES_NAME, raw_arguments, EXAMPLE)?;
        parsed.query = parsed.query.trim().to_owned();
        if parsed.query.chars().count() > MAX_QUERY_LENGTH {
            return Err(invalid_arguments_error(
                SEARCH_MESSAGES_NAME,
                &format!("query exceeds {MAX_QUERY_LENGTH} characters"),
                EXAMPLE,
            ));
        }
        if parsed.offset > SEARCH_OFFSET_CAP {
            return Err(invalid_arguments_error(
                SEARCH_MESSAGES_NAME,
                &format!("offset must be at most {SEARCH_OFFSET_CAP}"),
                EXAMPLE,
            ));
        }
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(
        &self,
        input: &CanonicalInput,
        _context: &ToolContext<R>,
    ) -> Option<String> {
        input
            .json
            .get("query")
            .and_then(Value::as_str)
            .filter(|query| !query.is_empty())
            .map(str::to_owned)
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        Box::pin(async move { execute_search_messages(context, input).await })
    }
}

struct SearchQueryResult {
    summary: SearchMatchSummary,
    rows: Vec<MessageSearchRow>,
    label_names: HashMap<String, String>,
}

enum SearchLoadOutcome {
    Results(SearchQueryResult),
    UnknownLabel(String),
}

struct SearchRenderInput {
    target: Option<String>,
    sort: SearchSort,
    offset: usize,
    results: SearchQueryResult,
}

async fn execute_search_messages<R: Runtime>(
    context: &ToolContext<R>,
    input: &CanonicalInput,
) -> ToolOutcome {
    let args: SearchMessagesArgs =
        match decode_canonical_input(SEARCH_MESSAGES_NAME, input, EXAMPLE) {
            Ok(value) => value,
            Err(failure) => return ToolOutcome::failed(failure, None),
        };
    let target = (!args.query.is_empty()).then(|| args.query.clone());
    let parsed = match query::parse(&args.query, Utc::now()) {
        Ok(value) => value,
        Err(error) => {
            return ToolOutcome::failed(
                ToolFailure::public(invalid_arguments_error(
                    SEARCH_MESSAGES_NAME,
                    &error.to_string(),
                    EXAMPLE,
                )),
                target,
            );
        }
    };
    let outcome = match load_search_results(context, &args, parsed).await {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, target),
    };
    match outcome {
        SearchLoadOutcome::Results(results) => render_search_results(
            context,
            SearchRenderInput {
                target: target,
                sort: args.sort,
                offset: args.offset,
                results: results,
            },
        ),
        SearchLoadOutcome::UnknownLabel(raw) => ToolOutcome::failed(
            ToolFailure::public(unknown_label_error(&raw, r#"{"query":"label:Inbox"}"#)),
            target,
        ),
    }
}

async fn load_search_results<R: Runtime>(
    context: &ToolContext<R>,
    args: &SearchMessagesArgs,
    parsed: ParsedQuery,
) -> Result<SearchLoadOutcome, ToolFailure> {
    let account_id = context.account_id.clone();
    let sort = MessageSearchSort::from(args.sort);
    let offset = args.offset as i64;
    context
        .storage
        .run(move |connection| {
            let labels = LabelRepository::list(connection, &account_id)?;
            let (resolved_parsed, scope) = match resolve_query_labels(parsed, &labels) {
                Ok(pair) => pair,
                Err(unknown) => return Ok(SearchLoadOutcome::UnknownLabel(unknown)),
            };
            let summary = SearchRepository::match_summary(
                connection,
                SearchCountQuery {
                    account_id: &account_id,
                    parsed: &resolved_parsed,
                    scope: &scope,
                },
            )?;
            let rows = SearchRepository::search_messages(
                connection,
                MessageSearchPageQuery {
                    account_id: &account_id,
                    parsed: &resolved_parsed,
                    scope: &scope,
                    sort: sort,
                    offset: offset,
                    limit: SEARCH_PAGE_SIZE as i64,
                },
            )?;
            let label_names = labels
                .into_iter()
                .map(|label| (label.id, label.name))
                .collect();
            Ok(SearchLoadOutcome::Results(SearchQueryResult {
                summary: summary,
                rows: rows,
                label_names: label_names,
            }))
        })
        .await
        .map_err(ToolFailure::storage)
}

fn resolve_query_labels(
    mut parsed: ParsedQuery,
    labels: &[Label],
) -> Result<(ParsedQuery, ScopeFilter), String> {
    let mut scope = scope::resolve(&SearchScope::Default);
    for predicate in &mut parsed.predicates {
        let PredicateKind::Label(raw_value) = &mut predicate.kind else {
            continue;
        };
        let Some(matched) = resolve_label(labels, raw_value) else {
            return Err(raw_value.clone());
        };
        *raw_value = matched.id.clone();
        if !predicate.negated {
            scope
                .excluded_labels
                .retain(|excluded| !excluded.eq_ignore_ascii_case(&matched.id));
        }
    }
    Ok((parsed, scope))
}

fn render_search_results<R: Runtime>(
    context: &ToolContext<R>,
    input: SearchRenderInput,
) -> ToolOutcome {
    let total = usize::try_from(input.results.summary.total).unwrap_or(0);
    if total == 0 {
        return empty_search_outcome(input.target, "Found 0 matching emails.".to_owned(), 0);
    }
    let matches = matching_emails_text(&input.results.summary);
    if input.results.rows.is_empty() {
        return empty_search_outcome(
            input.target,
            format!("{matches}. No results at offset {}.", input.offset),
            total,
        );
    }
    let start = input.offset + 1;
    let end = input.offset + input.results.rows.len();
    let label_names = &input.results.label_names;
    let collected = match collect_page_entries(
        &context.references,
        PageItems {
            items: &input.results.rows,
            identify: |row| message_identity(&row.message),
        },
        |reference, row| PageEntry {
            text: format_search_row(reference, row, label_names),
            shortened_notice: Some(read_message_notice(reference)),
        },
    ) {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, input.target),
    };
    let next_offset = end;
    let content = render_fitted_page(FittedPage {
        heading: format!(
            "{matches} (showing {start}-{end}, {}):",
            sort_order_label(input.sort)
        ),
        entries: collected.entries,
        footer: (next_offset < total).then(|| next_page_footer(next_offset)),
        separator: SEARCH_ROW_SEPARATOR,
        char_cap: context.result_char_cap,
    });
    let (preview, more_count) = rows_preview(&collected.preview_rows, total);
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: input.target,
            count: Some(total),
            preview: preview,
            more_count: more_count,
            references: collected.references,
            error: None,
            catalogue: None,
        },
    )
}

fn empty_search_outcome(target: Option<String>, content: String, total: usize) -> ToolOutcome {
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: target,
            count: Some(total),
            preview: Vec::new(),
            more_count: total,
            references: DisplayedReferences::default(),
            error: None,
            catalogue: None,
        },
    )
}

fn format_search_row(
    reference: usize,
    row: &MessageSearchRow,
    label_names: &HashMap<String, String>,
) -> String {
    let labels = row
        .label_ids
        .iter()
        .map(|id| {
            label_names
                .get(id)
                .map(String::as_str)
                .unwrap_or(id.as_str())
        })
        .collect::<Vec<_>>()
        .join(", ");
    let label_text = match labels.is_empty() {
        true => "none".to_owned(),
        false => labels,
    };
    let status = format_flags(row.message.is_unread, row.message.is_starred);
    let summary_line = format!(
        "[{reference}] {} | From: {} | Subject: {} | Labels: {label_text} | Status: {status} | Attachments: {}",
        format_date(row.message.sent_at),
        display_sender(&row.message.sender),
        display_subject(&row.message.subject),
        row.attachment_count,
    );
    let Some(preview) = format_snippet(&row.message.snippet) else {
        return summary_line;
    };
    format!("{summary_line}\n    Preview: {preview}")
}

fn matching_emails_text(summary: &SearchMatchSummary) -> String {
    let total = summary.total;
    let Some(span) = sent_span(summary) else {
        return format!("Found {total} matching emails");
    };
    format!("Found {total} matching emails, sent {span}")
}

fn sent_span(summary: &SearchMatchSummary) -> Option<String> {
    let oldest = format_date(summary.oldest_sent_at?);
    let newest = format_date(summary.newest_sent_at?);
    if oldest == newest {
        return Some(oldest);
    }
    Some(format!("{oldest} to {newest}"))
}

fn sort_order_label(sort: SearchSort) -> &'static str {
    match sort {
        SearchSort::Newest => NEWEST_FIRST_LABEL,
        SearchSort::Oldest => OLDEST_FIRST_LABEL,
    }
}

fn format_flags(is_unread: bool, is_starred: bool) -> &'static str {
    match (is_unread, is_starred) {
        (true, true) => "unread, starred",
        (true, false) => "unread",
        (false, true) => "read, starred",
        (false, false) => "read",
    }
}

fn format_snippet(snippet: &str) -> Option<String> {
    let compact = snippet.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return None;
    }
    Some(truncate_chars(&compact, SNIPPET_MAX_CHARS))
}

fn next_page_footer(next_offset: usize) -> String {
    if next_offset <= SEARCH_OFFSET_CAP {
        return format!(
            "More results available. Call search_messages with offset {next_offset} for the next page."
        );
    }
    format!(
        "Reached the {SEARCH_OFFSET_CAP}-result offset cap. Narrow your query to inspect earlier emails."
    )
}
