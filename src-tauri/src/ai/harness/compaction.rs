use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::{json, Value};
use tauri::Runtime;
use tokio::sync::Notify;

use crate::ai::{
    harness::{
        budget::{estimate_request_tokens, estimate_tokens, ContextBudgets},
        events::{ChatEventEmitter, ChatEventPayload, CompactionMode, CompactionScope},
        prompt::{render_compaction_prompt, render_compaction_request, CompactionRequestInput},
        references::ReferenceStore,
        session::wait_for_cancel,
        transcript::{PinnedCatalogue, ProviderMessagesInput, Transcript},
    },
    provider::{ChatCompletionRequest, Provider, ProviderError, ToolDefinition},
};

const SUMMARY_HEADINGS: [&str; 4] = [
    "QUESTIONS AND ANSWERS",
    "FACTS FOUND",
    "SEARCHES WITH NO RESULTS",
    "UNFINISHED",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionOutcome {
    Ready,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SummaryBudget {
    pub word_limit: usize,
    pub max_tokens: usize,
}

pub struct CompactionState {
    pub transcript: Transcript,
    pub summary: Option<String>,
}

pub struct CompactionContext<'a, R: Runtime> {
    pub provider: &'a Provider,
    pub model: &'a str,
    pub user_email: &'a str,
    pub base_system_prompt: &'a str,
    pub pinned: Option<&'a PinnedCatalogue>,
    pub tool_definitions: Option<&'a [ToolDefinition]>,
    pub references: &'a ReferenceStore,
    pub budgets: ContextBudgets,
    pub round: usize,
    pub cancel: &'a AtomicBool,
    pub cancel_notify: &'a Notify,
    pub emitter: &'a ChatEventEmitter<R>,
    pub part_counter: &'a AtomicUsize,
}

impl<R: Runtime> CompactionContext<'_, R> {
    fn next_part_id(&self) -> String {
        let next = self.part_counter.fetch_add(1, Ordering::SeqCst) + 1;
        format!("compaction-{next}")
    }

    fn summary_budget(&self) -> SummaryBudget {
        SummaryBudget {
            word_limit: self.budgets.summary_word_limit,
            max_tokens: self.budgets.compaction_max_tokens,
        }
    }
}

pub async fn compact_to_fit<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &mut CompactionState,
) -> CompactionOutcome {
    if fits_budget(context, state) {
        return CompactionOutcome::Ready;
    }
    if state.transcript.exchange_count() > 1 {
        let outcome = summarise_or_fallback(
            context,
            state,
            SummaryPlan {
                scope: CompactionScope::EarlierQuestions,
                force_shrink: false,
            },
        )
        .await;
        if outcome != CompactionOutcome::Ready || fits_budget(context, state) {
            return outcome;
        }
    }
    if has_older_current_rounds(&state.transcript) {
        let outcome = summarise_or_fallback(
            context,
            state,
            SummaryPlan {
                scope: CompactionScope::CurrentQuestion,
                force_shrink: false,
            },
        )
        .await;
        if outcome != CompactionOutcome::Ready || fits_budget(context, state) {
            return outcome;
        }
    }
    fallback_only(context, state, false)
}

pub async fn compact_for_overflow<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &mut CompactionState,
) -> CompactionOutcome {
    if state.transcript.exchange_count() > 1 {
        return summarise_or_fallback(
            context,
            state,
            SummaryPlan {
                scope: CompactionScope::EarlierQuestions,
                force_shrink: true,
            },
        )
        .await;
    }
    if has_older_current_rounds(&state.transcript) {
        return summarise_or_fallback(
            context,
            state,
            SummaryPlan {
                scope: CompactionScope::CurrentQuestion,
                force_shrink: true,
            },
        )
        .await;
    }
    fallback_only(context, state, true)
}

pub fn validate_summary(
    raw: &str,
    references: &ReferenceStore,
    budget: SummaryBudget,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = strip_unknown_references(trimmed, references)
        .trim()
        .to_owned();
    if cleaned.is_empty() {
        return None;
    }
    if !has_headings_in_order(&cleaned) {
        return None;
    }
    if cleaned.split_whitespace().count() > budget.word_limit {
        return None;
    }
    if estimate_tokens(&cleaned) > budget.max_tokens {
        return None;
    }
    Some(cleaned)
}

struct ReferenceScan<'a> {
    text: &'a str,
    references: &'a ReferenceStore,
}

pub fn strip_unknown_references(text: &str, references: &ReferenceStore) -> String {
    let scan = ReferenceScan {
        text: text,
        references: references,
    };
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        if let Some(next_index) = handle_bracket_token(&scan, index, &mut output) {
            index = next_index;
            continue;
        }
        let Some(character) = text[index..].chars().next() else {
            break;
        };
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn handle_bracket_token(
    scan: &ReferenceScan<'_>,
    index: usize,
    output: &mut String,
) -> Option<usize> {
    if scan.text.as_bytes().get(index) != Some(&b'[') {
        return None;
    }
    let (end, number) = parse_bracket_number(scan.text, index)?;
    let known = number >= 1 && scan.references.contains(number).unwrap_or(false);
    if known {
        output.push_str(&scan.text[index..=end]);
        return Some(end + 1);
    }
    trim_space_before_removed_marker(output, scan.text.get(end + 1..));
    Some(end + 1)
}

struct SummaryPlan {
    scope: CompactionScope,
    force_shrink: bool,
}

async fn summarise_or_fallback<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &mut CompactionState,
    plan: SummaryPlan,
) -> CompactionOutcome {
    let messages_before = state.transcript.message_count();
    let had_earlier_summary = state.summary.is_some();
    let event_round = match plan.scope {
        CompactionScope::EarlierQuestions => None,
        CompactionScope::CurrentQuestion => Some(context.round),
    };
    let Some(selection) = select_summary_span(context, state, plan.scope) else {
        return fallback_only(context, state, plan.force_shrink);
    };
    let part_id = context.next_part_id();
    context.emitter.emit(ChatEventPayload::CompactionStarted {
        part_id: part_id.clone(),
        scope: plan.scope,
        round: event_round,
    });
    match request_summary(context, selection.messages).await {
        SummaryAttempt::Cancelled => CompactionOutcome::Cancelled,
        SummaryAttempt::Valid(summary) => {
            apply_summary(state, selection.span, &summary);
            let messages_after = state.transcript.message_count();
            context.emitter.emit(ChatEventPayload::CompactionFinished {
                part_id: part_id,
                mode: CompactionMode::Summarised,
                messages_before: messages_before,
                messages_after: messages_after,
                summary: Some(summary),
                folds_earlier_summary: had_earlier_summary,
            });
            CompactionOutcome::Ready
        }
        SummaryAttempt::Unusable => apply_mechanical_fallback(
            context,
            state,
            FallbackPlan {
                part_id: part_id,
                messages_before: messages_before,
                force_shrink: plan.force_shrink,
            },
        ),
    }
}

fn fallback_only<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &mut CompactionState,
    force_shrink: bool,
) -> CompactionOutcome {
    let messages_before = state.transcript.message_count();
    let part_id = context.next_part_id();
    context.emitter.emit(ChatEventPayload::CompactionStarted {
        part_id: part_id.clone(),
        scope: CompactionScope::CurrentQuestion,
        round: Some(context.round),
    });
    apply_mechanical_fallback(
        context,
        state,
        FallbackPlan {
            part_id: part_id,
            messages_before: messages_before,
            force_shrink: force_shrink,
        },
    )
}

struct FallbackPlan {
    part_id: String,
    messages_before: usize,
    force_shrink: bool,
}

struct ReductionProgress {
    before_tokens: usize,
    force_shrink: bool,
    shrunk: bool,
}

fn apply_mechanical_fallback<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &mut CompactionState,
    plan: FallbackPlan,
) -> CompactionOutcome {
    let before_tokens = request_tokens(context, state);
    let mut progress = ReductionProgress {
        before_tokens: before_tokens,
        force_shrink: plan.force_shrink,
        shrunk: false,
    };
    while needs_more_reduction(context, state, &progress) {
        if state.transcript.stub_oldest_intact_result() {
            progress.shrunk = request_tokens(context, state) < before_tokens || progress.shrunk;
            continue;
        }
        if state.transcript.drop_oldest_exchange() || state.transcript.drop_oldest_current_turn() {
            progress.shrunk = true;
            continue;
        }
        break;
    }
    let after_tokens = request_tokens(context, state);
    let succeeded = after_tokens <= context.budgets.compaction_trigger
        && (!plan.force_shrink || after_tokens < before_tokens);
    let messages_after = state.transcript.message_count();
    let mode = match succeeded {
        true => CompactionMode::Fallback,
        false => CompactionMode::Failed,
    };
    context.emitter.emit(ChatEventPayload::CompactionFinished {
        part_id: plan.part_id,
        mode: mode,
        messages_before: plan.messages_before,
        messages_after: messages_after,
        summary: None,
        folds_earlier_summary: false,
    });
    match succeeded {
        true => CompactionOutcome::Ready,
        false => CompactionOutcome::Failed,
    }
}

fn needs_more_reduction<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &CompactionState,
    progress: &ReductionProgress,
) -> bool {
    let current_tokens = request_tokens(context, state);
    if current_tokens > context.budgets.compaction_trigger {
        return true;
    }
    progress.force_shrink && !progress.shrunk && current_tokens >= progress.before_tokens
}

enum SummaryAttempt {
    Valid(String),
    Unusable,
    Cancelled,
}

#[derive(Clone, Copy)]
struct SummarySpan {
    scope: CompactionScope,
    item_count: usize,
}

struct SummaryCandidate<'a> {
    span: SummarySpan,
    current_question: Option<&'a str>,
}

struct SummarySelection {
    span: SummarySpan,
    messages: Value,
}

fn select_summary_span<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &CompactionState,
    scope: CompactionScope,
) -> Option<SummarySelection> {
    let current_question = current_question_for(&state.transcript, scope);
    let largest_item_count = summarisable_item_count(&state.transcript, scope);
    (1..=largest_item_count).rev().find_map(|item_count| {
        fitting_summary_selection(
            context,
            state,
            SummaryCandidate {
                span: SummarySpan {
                    scope: scope,
                    item_count: item_count,
                },
                current_question: current_question,
            },
        )
    })
}

fn fitting_summary_selection<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &CompactionState,
    candidate: SummaryCandidate<'_>,
) -> Option<SummarySelection> {
    let labelled = render_span(&state.transcript, state.summary.as_deref(), candidate.span)?;
    let messages = summary_request_messages(
        context,
        &CompactionRequestInput {
            summary_word_limit: context.budgets.summary_word_limit,
            current_question: candidate.current_question,
            transcript: &labelled,
        },
    );
    let estimated_tokens = estimate_request_tokens(&messages, None);
    if estimated_tokens > context.budgets.summary_request_limit() {
        return None;
    }
    Some(SummarySelection {
        span: candidate.span,
        messages: messages,
    })
}

fn summary_request_messages<R: Runtime>(
    context: &CompactionContext<'_, R>,
    request_input: &CompactionRequestInput<'_>,
) -> Value {
    let system_prompt =
        render_compaction_prompt(context.user_email, context.budgets.summary_word_limit);
    let user_prompt = render_compaction_request(request_input);
    json!([
        {"role": "system", "content": system_prompt},
        {"role": "user", "content": user_prompt},
    ])
}

fn current_question_for(transcript: &Transcript, scope: CompactionScope) -> Option<&str> {
    match scope {
        CompactionScope::EarlierQuestions => None,
        CompactionScope::CurrentQuestion => transcript
            .current_exchange()
            .map(|exchange| exchange.question.as_str()),
    }
}

fn summarisable_item_count(transcript: &Transcript, scope: CompactionScope) -> usize {
    match scope {
        CompactionScope::EarlierQuestions => transcript.earlier_exchange_count(),
        CompactionScope::CurrentQuestion => transcript.older_current_turn_count(),
    }
}

async fn request_summary<R: Runtime>(
    context: &CompactionContext<'_, R>,
    messages: Value,
) -> SummaryAttempt {
    if context.cancel.load(Ordering::SeqCst) {
        return SummaryAttempt::Cancelled;
    }
    let max_tokens = i64::try_from(context.budgets.compaction_max_tokens).unwrap_or(i64::MAX);
    let request = ChatCompletionRequest {
        model: context.model,
        messages: messages,
        response_format: None,
        max_tokens: Some(max_tokens),
    };
    let result: Option<Result<String, ProviderError>> = tokio::select! {
        biased;
        () = wait_for_cancel(context.cancel, context.cancel_notify) => None,
        response = context.provider.chat_completion(request) => Some(response),
    };
    let Some(response) = result else {
        return SummaryAttempt::Cancelled;
    };
    if context.cancel.load(Ordering::SeqCst) {
        return SummaryAttempt::Cancelled;
    }
    let raw = match response {
        Ok(text) => text,
        Err(error) => {
            tracing::warn!(target: "ai", "compaction summary call failed: {error}");
            return SummaryAttempt::Unusable;
        }
    };
    match validate_summary(&raw, context.references, context.summary_budget()) {
        Some(valid) => SummaryAttempt::Valid(valid),
        None => {
            tracing::warn!(target: "ai", "compaction summary failed validation, falling back");
            SummaryAttempt::Unusable
        }
    }
}

fn render_span(
    transcript: &Transcript,
    earlier_summary: Option<&str>,
    span: SummarySpan,
) -> Option<String> {
    match span.scope {
        CompactionScope::EarlierQuestions => {
            transcript.render_earlier_exchanges_labelled(earlier_summary, span.item_count)
        }
        CompactionScope::CurrentQuestion => {
            transcript.render_current_older_rounds_labelled(earlier_summary, span.item_count)
        }
    }
}

fn apply_summary(state: &mut CompactionState, span: SummarySpan, summary: &str) {
    state.summary = Some(summary.to_owned());
    match span.scope {
        CompactionScope::EarlierQuestions => {
            state.transcript.drop_earlier_exchanges(span.item_count)
        }
        CompactionScope::CurrentQuestion => {
            state.transcript.drop_current_older_rounds(span.item_count)
        }
    }
}

fn has_older_current_rounds(transcript: &Transcript) -> bool {
    transcript.older_current_turn_count() > 0
}

fn request_tokens<R: Runtime>(
    context: &CompactionContext<'_, R>,
    state: &CompactionState,
) -> usize {
    let messages = state.transcript.to_provider_messages(ProviderMessagesInput {
        base_system_prompt: context.base_system_prompt,
        summary: state.summary.as_deref(),
        pinned: context.pinned,
    });
    estimate_request_tokens(&messages, context.tool_definitions)
}

fn fits_budget<R: Runtime>(context: &CompactionContext<'_, R>, state: &CompactionState) -> bool {
    request_tokens(context, state) <= context.budgets.compaction_trigger
}

fn has_headings_in_order(text: &str) -> bool {
    let mut heading_index = 0;
    for line in text.lines() {
        if heading_index < SUMMARY_HEADINGS.len() && line.trim() == SUMMARY_HEADINGS[heading_index] {
            heading_index += 1;
        }
    }
    heading_index == SUMMARY_HEADINGS.len()
}

fn parse_bracket_number(text: &str, open_index: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let start = open_index + 1;
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == start || bytes.get(end) != Some(&b']') {
        return None;
    }
    let number = text[start..end].parse::<usize>().ok()?;
    Some((end, number))
}

fn trim_space_before_removed_marker(output: &mut String, trailing: Option<&str>) {
    if !output.ends_with(' ') {
        return;
    }
    let next_char = trailing.and_then(|rest| rest.chars().next());
    let should_trim = match next_char {
        None => true,
        Some(character) => {
            character.is_whitespace() || matches!(character, '.' | ',' | ';' | ':' | '!' | '?' | ')')
        }
    };
    if should_trim {
        output.pop();
    }
}
