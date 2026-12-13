use std::{collections::HashMap, fmt::Display};

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::{
    ai::{
        chunker::{self, ChunkMessage},
        harness::references::MessageIdentity,
    },
    search::query::{self, PredicateKind},
    storage::{
        passage_body, similarity_from_distance, CandidatePassage, CandidateQuery, LabelRepository,
        PassageSource, RetrievalFilters, RetrievalRepository, CANDIDATE_BUDGET, SIMILARITY_FLOOR,
    },
};

use super::{
    decode_canonical_input, invalid_arguments_error, parse_json_args,
    rendering::{
        collect_page_entries, display_sender, display_subject, format_date, read_message_notice,
        render_fitted_page, resolve_label, rows_preview, unknown_label_error, FittedPage,
        PageEntry, PageItems,
    },
    semantic_index_usable, tool_schema, CanonicalInput, DisplayedReferences, Tool, ToolContext,
    ToolDisplay, ToolFailure, ToolFuture, ToolOutcome, EMBEDDING_FAILURE_MESSAGE,
    SEMANTIC_SEARCH_NAME,
};

const MIN_QUERY_CHARS: usize = 2;
const SEMANTIC_ROW_SEPARATOR: &str = "\n";
const MAX_QUERY_CHARS: usize = 200;
pub const SEMANTIC_MAX_HITS: usize = 8;
const EXAMPLE: &str =
    r#"{"query":"roof repair quote","filter":"from:bob@example.com has:attachment"}"#;
const ALLOWED_OPERATORS_HINT: &str = "from:, to:, label:, is:unread, is:read, is:starred, has:attachment, after:, before:, newer_than:, older_than:";

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SemanticSearchArgs {
    #[schemars(description = "The topic in plain words, 2 to 200 characters.")]
    pub query: String,
    #[schemars(
        description = "Optional structured filters: from:, to:, label:, is:unread, is:read, is:starred, has:attachment, after:, before:, newer_than:, older_than:. No free text or minus sign."
    )]
    #[serde(default)]
    pub filter: Option<String>,
}

pub struct SemanticSearchTool;

impl<R: Runtime> Tool<R> for SemanticSearchTool {
    fn name(&self) -> &'static str {
        SEMANTIC_SEARCH_NAME
    }

    fn description(&self) -> &'static str {
        "Find emails by meaning using the semantic index, with optional structured filters."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<SemanticSearchArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let mut parsed: SemanticSearchArgs =
            parse_json_args(SEMANTIC_SEARCH_NAME, raw_arguments, EXAMPLE)?;
        parsed.query = parsed.query.trim().to_owned();
        let len = parsed.query.chars().count();
        if len < MIN_QUERY_CHARS {
            return Err(invalid_arguments_error(
                SEMANTIC_SEARCH_NAME,
                "query must be at least 2 characters",
                EXAMPLE,
            ));
        }
        if len > MAX_QUERY_CHARS {
            return Err(invalid_arguments_error(
                SEMANTIC_SEARCH_NAME,
                "query must be at most 200 characters",
                EXAMPLE,
            ));
        }
        parsed.filter = parsed
            .filter
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if let Some(filter) = parsed.filter.as_deref() {
            validate_filter_syntax(filter)?;
        }
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(
        &self,
        input: &CanonicalInput,
        _context: &ToolContext<R>,
    ) -> Option<String> {
        let query = input.json.get("query").and_then(Value::as_str)?;
        if query.is_empty() {
            return None;
        }
        let filter = input
            .json
            .get("filter")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        Some(format_target(query, filter))
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        Box::pin(async move { execute_semantic_search(context, input).await })
    }
}

fn validate_filter_syntax(filter: &str) -> Result<(), String> {
    parse_semantic_filter(filter, Utc::now())
        .map(|_| ())
        .map_err(|problem| invalid_arguments_error(SEMANTIC_SEARCH_NAME, &problem, EXAMPLE))
}

fn format_target(query: &str, filter: Option<&str>) -> String {
    match filter {
        Some(filter) => format!("{query} · {filter}"),
        None => query.to_owned(),
    }
}

#[derive(Default)]
struct ParsedSemanticFilter {
    filters: RetrievalFilters,
    raw_label: Option<String>,
}

enum FilterToken {
    Negated(String),
    FreeText(String),
    Operator { key: String, value: String },
}

struct OperatorInput<'a> {
    key: &'a str,
    value: &'a str,
    now: DateTime<Utc>,
}

fn tokenize_filter(input: &str) -> Vec<FilterToken> {
    let chars: Vec<char> = input.chars().collect();
    let mut index = 0;
    let mut tokens = Vec::new();
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        tokens.push(read_filter_token(&chars, &mut index));
    }
    tokens
}

fn read_filter_token(chars: &[char], index: &mut usize) -> FilterToken {
    let start = *index;
    let mut in_quotes = false;
    while *index < chars.len() {
        let ch = chars[*index];
        if ch == '"' {
            in_quotes = !in_quotes;
            *index += 1;
            continue;
        }
        if ch.is_whitespace() && !in_quotes {
            break;
        }
        *index += 1;
    }
    let raw: String = chars[start..*index].iter().collect();
    if raw.starts_with('-') {
        return FilterToken::Negated(raw);
    }
    let Some(colon) = raw.find(':') else {
        return FilterToken::FreeText(raw);
    };
    let key = raw[..colon].to_ascii_lowercase();
    let value = unquote(raw[colon + 1..].trim());
    FilterToken::Operator {
        key: key,
        value: value,
    }
}

fn unquote(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        return value[1..value.len() - 1].trim().to_owned();
    }
    value.to_owned()
}

type OperatorApplier = fn(&mut ParsedSemanticFilter, OperatorInput<'_>) -> Result<(), String>;

const OPERATOR_TABLE: &[(&str, OperatorApplier)] = &[
    ("from", apply_from),
    ("to", apply_to),
    ("label", apply_label),
    ("is", apply_is),
    ("has", apply_has),
    ("after", apply_date_from),
    ("newer_than", apply_date_from),
    ("before", apply_date_to),
    ("older_than", apply_date_to),
];

fn parse_semantic_filter(
    input: &str,
    now: DateTime<Utc>,
) -> Result<ParsedSemanticFilter, String> {
    let mut parsed = ParsedSemanticFilter::default();
    for token in tokenize_filter(input) {
        apply_filter_token(&mut parsed, token, now)?;
    }
    Ok(parsed)
}

fn apply_filter_token(
    parsed: &mut ParsedSemanticFilter,
    token: FilterToken,
    now: DateTime<Utc>,
) -> Result<(), String> {
    match token {
        FilterToken::Negated(raw) => Err(format!(
            "negation \"{raw}\" is not allowed in filter; allowed filters are {ALLOWED_OPERATORS_HINT}"
        )),
        FilterToken::FreeText(raw) => Err(format!(
            "free-text word \"{raw}\" is not allowed in filter; put plain words in query and use only {ALLOWED_OPERATORS_HINT}"
        )),
        FilterToken::Operator { key, value } => apply_operator_token(
            parsed,
            OperatorInput {
                key: &key,
                value: &value,
                now: now,
            },
        ),
    }
}

fn apply_operator_token(
    parsed: &mut ParsedSemanticFilter,
    input: OperatorInput<'_>,
) -> Result<(), String> {
    if input.value.is_empty() {
        return Err(format!("filter operator {}: requires a value", input.key));
    }
    let Some((_, applier)) = OPERATOR_TABLE
        .iter()
        .find(|(candidate, _)| *candidate == input.key)
    else {
        return Err(format!(
            "unsupported filter operator {}:; allowed filters are {ALLOWED_OPERATORS_HINT}",
            input.key
        ));
    };
    applier(parsed, input)
}

fn set_once<T>(slot: &mut Option<T>, value: T, label: &str) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("duplicate {label} filter is not allowed"));
    }
    *slot = Some(value);
    Ok(())
}

fn apply_from(parsed: &mut ParsedSemanticFilter, input: OperatorInput<'_>) -> Result<(), String> {
    set_once(&mut parsed.filters.sender, input.value.to_owned(), "from:")
}

fn apply_to(parsed: &mut ParsedSemanticFilter, input: OperatorInput<'_>) -> Result<(), String> {
    set_once(&mut parsed.filters.recipient, input.value.to_owned(), "to:")
}

fn apply_label(parsed: &mut ParsedSemanticFilter, input: OperatorInput<'_>) -> Result<(), String> {
    set_once(&mut parsed.raw_label, input.value.to_owned(), "label:")
}

fn apply_is(parsed: &mut ParsedSemanticFilter, input: OperatorInput<'_>) -> Result<(), String> {
    match input.value.to_ascii_lowercase().as_str() {
        "unread" => set_once(&mut parsed.filters.is_read, false, "is:unread/is:read"),
        "read" => set_once(&mut parsed.filters.is_read, true, "is:unread/is:read"),
        "starred" => set_once(&mut parsed.filters.is_starred, true, "is:starred"),
        _ => Err(format!(
            "unsupported filter is:{}; allowed values are is:unread, is:read, is:starred",
            input.value
        )),
    }
}

fn apply_has(parsed: &mut ParsedSemanticFilter, input: OperatorInput<'_>) -> Result<(), String> {
    if input.value.eq_ignore_ascii_case("attachment") {
        return set_once(&mut parsed.filters.has_attachment, true, "has:attachment");
    }
    Err(format!(
        "unsupported filter has:{}; only has:attachment is allowed",
        input.value
    ))
}

fn apply_date_from(
    parsed: &mut ParsedSemanticFilter,
    input: OperatorInput<'_>,
) -> Result<(), String> {
    let query_result = query::parse(&format!("{}:{}", input.key, input.value), input.now)
        .map_err(|error| error.to_string())?;
    let cutoff = query_result
        .predicates
        .first()
        .and_then(|predicate| match predicate.kind {
            PredicateKind::SentAfter(cutoff) if !query_result.has_text_term => Some(cutoff),
            _ => None,
        })
        .ok_or_else(|| format!("invalid date or duration for {}:{}", input.key, input.value))?;
    set_once(&mut parsed.filters.date_from, cutoff, "after:/newer_than:")
}

fn apply_date_to(
    parsed: &mut ParsedSemanticFilter,
    input: OperatorInput<'_>,
) -> Result<(), String> {
    let query_result = query::parse(&format!("{}:{}", input.key, input.value), input.now)
        .map_err(|error| error.to_string())?;
    let cutoff = query_result
        .predicates
        .first()
        .and_then(|predicate| match predicate.kind {
            PredicateKind::SentBefore(cutoff) if !query_result.has_text_term => Some(cutoff),
            _ => None,
        })
        .ok_or_else(|| format!("invalid date or duration for {}:{}", input.key, input.value))?;
    set_once(&mut parsed.filters.date_to, cutoff, "before:/older_than:")
}

struct SemanticHit {
    candidate: CandidatePassage,
    source: PassageSource,
    passage: String,
}

struct SemanticRenderInput {
    query: String,
    target: Option<String>,
    hits: Vec<SemanticHit>,
}

async fn execute_semantic_search<R: Runtime>(
    context: &ToolContext<R>,
    input: &CanonicalInput,
) -> ToolOutcome {
    let args: SemanticSearchArgs =
        match decode_canonical_input(SEMANTIC_SEARCH_NAME, input, EXAMPLE) {
            Ok(value) => value,
            Err(failure) => return ToolOutcome::failed(failure, None),
        };
    let target = Some(format_target(&args.query, args.filter.as_deref()));
    let usable = match semantic_index_usable(&context.service, &context.account_id).await {
        Ok(value) => value,
        Err(error) => return ToolOutcome::failed(ToolFailure::storage(error), target),
    };
    if !usable {
        return ToolOutcome::failed(
            ToolFailure::public(
                "Semantic search is not available for this account. Use search_messages instead.",
            ),
            target,
        );
    }
    let filters = match resolve_semantic_filters(context, args.filter.as_deref()).await {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, target),
    };
    let vector = match embed_query(context, &args.query).await {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, target),
    };
    let hits = match load_semantic_hits(context, vector, filters).await {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, target),
    };
    render_semantic_hits(
        context,
        SemanticRenderInput {
            query: args.query,
            target: target,
            hits: hits,
        },
    )
}

async fn resolve_semantic_filters<R: Runtime>(
    context: &ToolContext<R>,
    raw_filter: Option<&str>,
) -> Result<RetrievalFilters, ToolFailure> {
    let parsed = match raw_filter {
        Some(raw) => parse_semantic_filter(raw, Utc::now()).map_err(|problem| {
            ToolFailure::public(invalid_arguments_error(
                SEMANTIC_SEARCH_NAME,
                &problem,
                EXAMPLE,
            ))
        })?,
        None => ParsedSemanticFilter::default(),
    };
    let mut filters = parsed.filters;
    let Some(raw_label) = parsed.raw_label else {
        return Ok(filters);
    };
    let account_id = context.account_id.clone();
    let label_lookup = raw_label.clone();
    let resolved = context
        .storage
        .run(move |connection| {
            let labels = LabelRepository::list(connection, &account_id)?;
            Ok(resolve_label(&labels, &label_lookup).map(|label| label.name.clone()))
        })
        .await
        .map_err(ToolFailure::storage)?;
    let Some(name) = resolved else {
        return Err(ToolFailure::public(unknown_label_error(
            &raw_label,
            r#"{"query":"invoice","filter":"label:Inbox"}"#,
        )));
    };
    filters.folder = Some(name);
    Ok(filters)
}

async fn load_semantic_hits<R: Runtime>(
    context: &ToolContext<R>,
    vector: Vec<f32>,
    filters: RetrievalFilters,
) -> Result<Vec<SemanticHit>, ToolFailure> {
    let account_id = context.account_id.clone();
    context
        .storage
        .run(move |connection| {
            let candidates = RetrievalRepository::candidates(
                connection,
                &CandidateQuery {
                    account_id: &account_id,
                    vector: &vector,
                    limit: CANDIDATE_BUDGET,
                    filters: &filters,
                },
            )?;
            let best = select_best_candidates(candidates);
            if best.is_empty() {
                return Ok(Vec::new());
            }
            let seqs: Vec<i64> = best.iter().map(|entry| entry.message_seq).collect();
            let sources: HashMap<i64, PassageSource> =
                RetrievalRepository::sources(connection, &account_id, &seqs)?
                    .into_iter()
                    .map(|source| (source.message_seq, source))
                    .collect();
            let hits = best
                .into_iter()
                .filter_map(|candidate| {
                    let source = sources.get(&candidate.message_seq)?.clone();
                    let passage = rebuild_passage(&source, candidate.chunk_index);
                    Some(SemanticHit {
                        candidate: candidate,
                        source: source,
                        passage: passage,
                    })
                })
                .collect();
            Ok(hits)
        })
        .await
        .map_err(ToolFailure::storage)
}

async fn embed_query<R: Runtime>(
    context: &ToolContext<R>,
    query: &str,
) -> Result<Vec<f32>, ToolFailure> {
    let config = context
        .service
        .config_for(&context.account_id)
        .await
        .map_err(embedding_failure)?;
    let model = config
        .embedding_model
        .ok_or_else(|| embedding_failure("no embedding model is configured"))?;
    let provider = context
        .service
        .embedding_provider(&context.account_id)
        .await
        .map_err(embedding_failure)?;
    let vector = provider
        .embed(&model, vec![query.to_owned()])
        .await
        .map_err(embedding_failure)?
        .into_iter()
        .next()
        .ok_or_else(|| embedding_failure("provider returned no embedding"))?;
    if vector.is_empty() {
        return Err(embedding_failure("provider returned an empty embedding"));
    }
    Ok(vector)
}

fn embedding_failure(diagnostic: impl Display) -> ToolFailure {
    ToolFailure::internal(EMBEDDING_FAILURE_MESSAGE, diagnostic)
}

fn select_best_candidates(candidates: Vec<CandidatePassage>) -> Vec<CandidatePassage> {
    let mut best_by_message: HashMap<i64, CandidatePassage> = HashMap::new();
    for candidate in candidates {
        if similarity_from_distance(candidate.distance) < SIMILARITY_FLOOR {
            continue;
        }
        let replace = best_by_message
            .get(&candidate.message_seq)
            .is_none_or(|existing| candidate.distance < existing.distance);
        if replace {
            best_by_message.insert(candidate.message_seq, candidate);
        }
    }
    let mut ranked: Vec<CandidatePassage> = best_by_message.into_values().collect();
    ranked.sort_by(|left, right| {
        left.distance
            .total_cmp(&right.distance)
            .then_with(|| right.sent_at.cmp(&left.sent_at))
            .then_with(|| right.message_seq.cmp(&left.message_seq))
    });
    ranked.truncate(SEMANTIC_MAX_HITS);
    ranked
}

fn rebuild_passage(source: &PassageSource, chunk_index: i64) -> String {
    let chunks = chunker::chunks(&ChunkMessage {
        sender: &source.sender,
        recipients: &source.recipients,
        subject: &source.subject,
        truncated_body: source.truncated_body.as_deref(),
        plain_body: source.plain_body.as_deref(),
        html_body: source.html_body.as_deref(),
    });
    let index = usize::try_from(chunk_index).unwrap_or(0);
    let selected = chunks
        .get(index)
        .or_else(|| chunks.first())
        .map(String::as_str)
        .unwrap_or_default();
    let effective_index = match chunks.get(index) {
        Some(_) => index,
        None => 0,
    };
    let body = passage_body(effective_index, selected).trim();
    if body.is_empty() {
        return "(no matching passage)".to_owned();
    }
    body.to_owned()
}

fn render_semantic_hits<R: Runtime>(
    context: &ToolContext<R>,
    input: SemanticRenderInput,
) -> ToolOutcome {
    if input.hits.is_empty() {
        return ToolOutcome::done(
            format!("No emails matched \"{}\" by meaning.", input.query),
            ToolDisplay {
                target: input.target,
                count: Some(0),
                preview: Vec::new(),
                more_count: 0,
                references: DisplayedReferences::default(),
                error: None,
                catalogue: None,
            },
        );
    }
    let collected = match collect_page_entries(
        &context.references,
        PageItems {
            items: &input.hits,
            identify: semantic_hit_identity,
        },
        semantic_page_entry,
    ) {
        Ok(value) => value,
        Err(failure) => return ToolOutcome::failed(failure, input.target),
    };
    let content = render_fitted_page(FittedPage {
        heading: format!(
            "Semantic matches for \"{}\" ({}):",
            input.query,
            input.hits.len()
        ),
        entries: collected.entries,
        footer: None,
        separator: SEMANTIC_ROW_SEPARATOR,
        char_cap: context.result_char_cap,
    });
    let (preview, more_count) = rows_preview(&collected.preview_rows, input.hits.len());
    ToolOutcome::done(
        content,
        ToolDisplay {
            target: input.target,
            count: Some(input.hits.len()),
            preview: preview,
            more_count: more_count,
            references: collected.references,
            error: None,
            catalogue: None,
        },
    )
}

fn semantic_hit_identity(hit: &SemanticHit) -> MessageIdentity {
    MessageIdentity {
        message_id: hit.source.message_id.clone(),
        thread_id: hit.source.thread_id.clone(),
        sender: hit.source.sender.clone(),
        subject: hit.source.subject.clone(),
        sent_at: hit.source.sent_at,
    }
}

fn semantic_page_entry(reference: usize, hit: &SemanticHit) -> PageEntry {
    let score = similarity_from_distance(hit.candidate.distance);
    PageEntry {
        text: format!(
            "[{reference}] {} | From: {} | Subject: {} | Match: {:.2}\n    Passage: {}",
            format_date(hit.source.sent_at),
            display_sender(&hit.source.sender),
            display_subject(&hit.source.subject),
            score,
            hit.passage,
        ),
        shortened_notice: Some(read_message_notice(reference)),
    }
}
