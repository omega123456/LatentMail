pub mod budget;
pub mod compaction;
pub mod events;
pub mod hooks;
pub mod prompt;
pub mod references;
pub mod session;
pub mod transcript;

use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use serde_json::{json, Value};
use tauri::{AppHandle, Runtime};

use crate::{
    ai::{
        provider::{
            Provider, ProviderError, RoundDelta, RoundOutput, RoundRequest, Thinking, ToolCall,
            ToolDefinition,
        },
        tools::{
            current_context::CURRENT_CONTEXT_NAME, display_target_safely, execute_safely,
            parse_safely, search_messages::SEARCH_MESSAGES_NAME, unknown_tool_error,
            CanonicalInput, CatalogueDetail, Tool, ToolCatalogue, ToolContext, ToolFailure,
            ToolOutcome, ToolOutcomeStatus, ToolRegistry, LIST_TOOLS_NAME,
        },
        AiService,
    },
    storage::{ThinkingLevel, DEFAULT_CONTEXT_WINDOW_TOKENS},
};

use self::{
    budget::{fixed_overhead_tokens, ContextBudgets, HarnessLimits},
    compaction::{
        compact_for_overflow, compact_to_fit, CompactionContext, CompactionOutcome, CompactionState,
    },
    events::{
        elapsed_millis, ChatErrorKind, ChatEventEmitter, ChatEventPayload, ChatOutcome, ChatSource,
        DoneEvent, EventIdentity, ModelPhase,
    },
    prompt::{render_system_prompt, render_tool_reference, SystemPromptInput},
    hooks::{
        AcceptedCall, BatchResult, CandidateCall, HookSet, Observation, PostRoundDecision,
        PreToolContext, PreToolDecision,
    },
    session::{
        wait_for_cancel, ConversationCommit, SessionBeginRequest, SessionRegistry, SessionRun,
    },
    transcript::{
        ContextReading, ExchangeStart, PinnedCatalogue, ProviderMessagesInput, ToolCallRecord,
        ToolResultRecord, TranscriptTurn,
    },
};

pub const QUESTION_LIMIT: usize = 2000;
pub const ROUND_LIMIT_PROMPT: &str = "Answer now.";

const MAX_PREVIEW_LINES: usize = 3;
const CATALOGUE_ROUND_CALL_COUNT: usize = 1;

pub struct HarnessConfig<R: Runtime> {
    pub registry: ToolRegistry<R>,
    pub limits: HarnessLimits,
}

impl<R: Runtime> Default for HarnessConfig<R> {
    fn default() -> Self {
        Self {
            registry: ToolRegistry::default_registry(),
            limits: HarnessLimits::default(),
        }
    }
}

pub struct StartRunInput<'a, R: Runtime> {
    pub app: AppHandle<R>,
    pub service: &'a AiService,
    pub request: SessionBeginRequest<'a>,
    pub thinking_override: Option<ThinkingLevel>,
}

pub fn validate_question(question: &str) -> Result<String, String> {
    let trimmed = question.trim();
    if trimmed.is_empty() {
        return Err("Ask a question first".to_owned());
    }
    if trimmed.chars().count() > QUESTION_LIMIT {
        return Err(format!(
            "Questions are limited to {QUESTION_LIMIT} characters"
        ));
    }
    Ok(trimmed.to_owned())
}

fn stored_token_count(stored: i64, fallback: i64) -> usize {
    usize::try_from(stored).unwrap_or(usize::try_from(fallback).unwrap_or_default())
}

pub async fn start<R: Runtime>(input: StartRunInput<'_, R>) -> Result<String, String> {
    start_with(input, HarnessConfig::default()).await
}

pub async fn start_with<R: Runtime>(
    input: StartRunInput<'_, R>,
    config: HarnessConfig<R>,
) -> Result<String, String> {
    let question = validate_question(input.request.question)?;
    input.service.chat_ready(input.request.account_id).await?;
    let account_email = input.service.account_email(input.request.account_id).await?;
    let account_config = input.service.config_for(input.request.account_id).await?;
    let chat_model = account_config
        .chat_model
        .ok_or_else(|| "Select a chat model first".to_owned())?;
    let level = input
        .thinking_override
        .unwrap_or(account_config.thinking_level);
    let thinking = Thinking {
        level: level,
        budget_tokens: stored_token_count(
            level.budget_tokens(account_config.thinking_budget_tokens),
            level.default_budget_tokens(),
        ),
    };
    let context_window = stored_token_count(
        account_config.context_window_tokens,
        DEFAULT_CONTEXT_WINDOW_TOKENS,
    );
    let provider = input
        .service
        .chat_provider(input.request.account_id)
        .await?;
    let run = input.service.session().begin(SessionBeginRequest {
        account_id: input.request.account_id,
        session_id: input.request.session_id,
        question: &question,
        open_thread_id: input.request.open_thread_id,
    })?;
    let request_id = run.request_id.clone();
    let guard = RetireGuard {
        session: input.service.session().clone(),
        request_id: request_id.clone(),
    };
    let runner_input = RunnerInit {
        app: input.app,
        service: input.service.clone(),
        provider: provider,
        config: config,
        run: run,
        account_email: account_email,
        chat_model: chat_model,
        thinking: thinking,
        context_window: context_window,
    };
    tokio::spawn(async move {
        let _retire = guard;
        execute_run(runner_input).await;
    });
    Ok(request_id)
}

struct RetireGuard {
    session: SessionRegistry,
    request_id: String,
}

impl Drop for RetireGuard {
    fn drop(&mut self) {
        let _ = self.session.retire(&self.request_id);
    }
}

struct RunnerInit<R: Runtime> {
    app: AppHandle<R>,
    service: AiService,
    provider: Provider,
    config: HarnessConfig<R>,
    run: SessionRun,
    account_email: String,
    chat_model: String,
    thinking: Thinking,
    context_window: usize,
}

async fn execute_run<R: Runtime>(init: RunnerInit<R>) {
    let identity = EventIdentity {
        request_id: init.run.request_id.clone(),
        session_id: init.run.session_id.clone(),
        account_id: init.run.account_id.clone(),
    };
    let emitter = ChatEventEmitter::new(init.app.clone(), identity);
    emitter.emit(ChatEventPayload::Started);
    if init.run.cancel.load(Ordering::SeqCst) {
        emitter.emit_done(DoneEvent {
            outcome: ChatOutcome::Stopped,
            final_round: 0,
            error_kind: None,
        });
        return;
    }
    let catalogue = match init
        .config
        .registry
        .catalogue_for_account(&init.service, &init.run.account_id)
        .await
    {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(target: "ai", "failed to build tool catalogue: {error}");
            emitter.emit_done(DoneEvent {
                outcome: ChatOutcome::Failed,
                final_round: 0,
                error_kind: Some(ChatErrorKind::ProviderError),
            });
            return;
        }
    };
    let mut runner = HarnessRunner::new(init, emitter, catalogue);
    runner.run().await;
}

enum RoundStep {
    Continue,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoundMode {
    Investigate,
    ForcedAnswer,
    ForcedAnswerWithoutTools,
}

impl RoundMode {
    fn offered_tools(self, definitions: &[ToolDefinition]) -> Option<&[ToolDefinition]> {
        let offers_tools = matches!(self, Self::Investigate | Self::ForcedAnswer);
        offers_tools.then_some(definitions)
    }

    fn phase(self) -> ModelPhase {
        match self {
            Self::Investigate => ModelPhase::Model,
            Self::ForcedAnswer | Self::ForcedAnswerWithoutTools => ModelPhase::FinalAnswer,
        }
    }
}

struct CompactionTrigger {
    round: usize,
    mode: RoundMode,
    overflow_recovery: bool,
}

struct HarnessRunner<R: Runtime> {
    app: AppHandle<R>,
    service: AiService,
    provider: Provider,
    limits: HarnessLimits,
    run: SessionRun,
    emitter: ChatEventEmitter<R>,
    account_email: String,
    chat_model: String,
    part_counter: AtomicUsize,
    call_ids: HashSet<String>,
    hooks: HookSet,
    request_visible_text: String,
    base_system_prompt: String,
    budgets: ContextBudgets,
    catalogue: ToolCatalogue<R>,
    tool_definitions: Vec<ToolDefinition>,
    compaction_state: CompactionState,
    pinned_catalogue: Option<PinnedCatalogue>,
}

impl<R: Runtime> HarnessRunner<R> {
    fn new(init: RunnerInit<R>, emitter: ChatEventEmitter<R>, catalogue: ToolCatalogue<R>) -> Self {
        let base_system_prompt = init
            .run
            .conversation
            .system_prompt
            .clone()
            .unwrap_or_else(|| {
                render_system_prompt(&SystemPromptInput {
                    user_email: &init.account_email,
                    round_limit: init.config.limits.round_limit,
                })
            });
        let tool_definitions = catalogue.definitions();
        let tool_reference = render_tool_reference(catalogue.semantic_available());
        let fixed_overhead =
            fixed_overhead_tokens(&base_system_prompt, &tool_reference, &tool_definitions);
        let budgets = ContextBudgets::derive(init.context_window, init.thinking, fixed_overhead);
        let compaction_state = CompactionState {
            transcript: init.run.conversation.transcript.clone(),
            summary: init.run.conversation.summary.clone(),
        };
        let pinned_catalogue = init.run.conversation.pinned_catalogue.clone();
        Self {
            app: init.app,
            service: init.service,
            provider: init.provider,
            limits: init.config.limits,
            run: init.run,
            emitter: emitter,
            account_email: init.account_email,
            chat_model: init.chat_model,
            part_counter: AtomicUsize::new(0),
            call_ids: HashSet::new(),
            hooks: HookSet::standard(),
            request_visible_text: String::new(),
            base_system_prompt: base_system_prompt,
            budgets: budgets,
            catalogue: catalogue,
            tool_definitions: tool_definitions,
            compaction_state: compaction_state,
            pinned_catalogue: pinned_catalogue,
        }
    }

    async fn run(&mut self) {
        let context_reading = self.read_current_context().await;
        self.compaction_state.transcript.push_exchange(ExchangeStart {
            question: self.run.question.clone(),
            context_reading: context_reading,
        });
        if !self.ensure_catalogue_pinned().await {
            self.finish_stopped(0, None);
            return;
        }
        let round_limit = self.limits.round_limit.max(1);
        let mut round = 1;
        while round <= round_limit
            && matches!(self.step_round(round, round_limit).await, RoundStep::Continue)
        {
            round += 1;
        }
    }

    async fn step_round(&mut self, round: usize, round_limit: usize) -> RoundStep {
        if self.is_cancelled() {
            self.finish_stopped(round - 1, None);
            return RoundStep::Done;
        }
        let output = match self.run_model_round(round, RoundMode::Investigate).await {
            ModelRoundOutcome::Completed(output) => output,
            ModelRoundOutcome::Cancelled(partial) => {
                self.finish_stopped(round, partial);
                return RoundStep::Done;
            }
            ModelRoundOutcome::Failed(kind) => {
                self.finish_failed(round, kind);
                return RoundStep::Done;
            }
        };
        self.record_visible_text(&output.text);
        if output.tool_calls.is_empty() {
            self.compaction_state
                .transcript
                .push_turn(TranscriptTurn::AssistantText { text: output.text });
            self.finish_answered(ChatOutcome::Complete, round);
            return RoundStep::Done;
        }
        let Some(executed) = self.execute_round_tools(round, output).await else {
            self.finish_stopped(round, None);
            return RoundStep::Done;
        };
        self.compaction_state.transcript.push_turn(executed.turn);
        if round == round_limit {
            self.run_forced_final_round(round + 1, ChatOutcome::RoundLimit).await;
            return RoundStep::Done;
        }
        self.apply_post_round(round, executed.decision).await
    }

    async fn apply_post_round(&mut self, round: usize, decision: PostRoundDecision) -> RoundStep {
        match decision {
            PostRoundDecision::Continue => RoundStep::Continue,
            PostRoundDecision::Notice(text) => {
                self.compaction_state.transcript.push_turn(TranscriptTurn::UserNotice { text });
                RoundStep::Continue
            }
            PostRoundDecision::Answer => {
                self.run_forced_final_round(round + 1, ChatOutcome::SearchStalled).await;
                RoundStep::Done
            }
        }
    }

    async fn ensure_catalogue_pinned(&mut self) -> bool {
        let needs_run = self
            .pinned_catalogue
            .as_ref()
            .is_none_or(|pinned| pinned.fingerprint != self.catalogue.fingerprint());
        if !needs_run {
            return true;
        }
        let first_run = self.pinned_catalogue.is_none();
        let previous_tools = self
            .pinned_catalogue
            .as_ref()
            .map(|pinned| pinned.model_tool_names.clone())
            .unwrap_or_default();
        let call_id = self.next_part_id("call-list-tools");
        self.call_ids.insert(call_id.clone());
        self.emitter.emit(ChatEventPayload::ToolCallStarted {
            call_id: call_id.clone(),
            round: 0,
            calls_in_round: CATALOGUE_ROUND_CALL_COUNT,
            tool: LIST_TOOLS_NAME.to_owned(),
            target: None,
            input: json!({}),
        });
        let started_at = Utc::now();
        let Some(outcome) = self.run_list_tools().await else {
            return false;
        };
        let duration_millis = elapsed_millis(started_at);
        self.record_list_tools_outcome(ListToolsResult {
            call_id: call_id,
            first_run: first_run,
            previous_tools: previous_tools,
            outcome: outcome,
            duration_millis: duration_millis,
        });
        true
    }

    fn record_list_tools_outcome(&mut self, result: ListToolsResult) {
        let model_tool_names = self.catalogue.model_tool_names();
        let (added, removed) = match result.first_run {
            true => (Vec::new(), Vec::new()),
            false => self.catalogue.diff(&result.previous_tools),
        };
        if result.outcome.status == ToolOutcomeStatus::Done {
            self.pinned_catalogue = Some(PinnedCatalogue {
                fingerprint: self.catalogue.fingerprint().to_owned(),
                call_id: result.call_id.clone(),
                result_text: result.outcome.content,
                model_tool_names: model_tool_names.clone(),
            });
            self.emitter.emit(ChatEventPayload::ToolCallFinished {
                call_id: result.call_id,
                round: 0,
                outcome: ToolOutcomeStatus::Done,
                count: Some(model_tool_names.len()),
                preview: Vec::new(),
                more_count: 0,
                references: Vec::new(),
                error: None,
                duration_millis: result.duration_millis,
                catalogue: Some(CatalogueDetail {
                    tool_names: model_tool_names,
                    added: added,
                    removed: removed,
                    first_run: result.first_run,
                }),
            });
            return;
        }
        self.emitter.emit(ChatEventPayload::ToolCallFinished {
            call_id: result.call_id,
            round: 0,
            outcome: ToolOutcomeStatus::Failed,
            count: None,
            preview: Vec::new(),
            more_count: 0,
            references: Vec::new(),
            error: result.outcome.display.error,
            duration_millis: result.duration_millis,
            catalogue: None,
        });
    }

    async fn run_list_tools(&self) -> Option<ToolOutcome> {
        let Some(tool) = self.catalogue.get(LIST_TOOLS_NAME) else {
            return Some(unknown_tool_error(LIST_TOOLS_NAME, &self.catalogue.names()));
        };
        let context = self.build_tool_context(usize::MAX);
        let input = CanonicalInput::from_value(json!({}));
        let timed = async {
            match tokio::time::timeout(
                self.limits.per_tool_timeout,
                execute_safely(tool, context, input),
            )
            .await
            {
                Ok(outcome) => outcome,
                Err(_) => timed_out_outcome(LIST_TOOLS_NAME),
            }
        };
        tokio::select! {
            biased;
            () = wait_for_cancel(&self.run.cancel, &self.run.cancel_notify) => None,
            outcome = timed => Some(outcome),
        }
    }

    async fn run_forced_final_round(&mut self, final_round: usize, reason: ChatOutcome) {
        self.compaction_state
            .transcript
            .push_turn(TranscriptTurn::UserNotice {
                text: ROUND_LIMIT_PROMPT.to_owned(),
            });
        match self.run_forced_answer(final_round).await {
            ModelRoundOutcome::Completed(output) if output.text.trim().is_empty() => {
                self.finish_failed(final_round, ChatErrorKind::InvalidResponse);
            }
            ModelRoundOutcome::Completed(output) => {
                self.record_visible_text(&output.text);
                self.compaction_state
                    .transcript
                    .push_turn(TranscriptTurn::AssistantText { text: output.text });
                self.finish_answered(reason, final_round);
            }
            ModelRoundOutcome::Cancelled(partial) => {
                self.finish_stopped(final_round, partial);
            }
            ModelRoundOutcome::Failed(kind) => {
                self.finish_failed(final_round, kind);
            }
        }
    }

    async fn run_forced_answer(&mut self, final_round: usize) -> ModelRoundOutcome {
        let outcome = self
            .run_model_round(final_round, RoundMode::ForcedAnswer)
            .await;
        if !called_tools_anyway(&outcome) {
            return outcome;
        }
        tracing::debug!(
            target: "ai",
            "model called tools in the forced answer on round {final_round}; asking again without tools"
        );
        self.run_model_round(final_round, RoundMode::ForcedAnswerWithoutTools)
            .await
    }

    async fn read_current_context(&self) -> Option<ContextReading> {
        let tool = self.catalogue.get(CURRENT_CONTEXT_NAME)?;
        let context = self.build_tool_context(usize::MAX);
        let input = CanonicalInput::from_value(json!({}));
        let outcome = execute_safely(tool, context, input).await;
        if outcome.status != ToolOutcomeStatus::Done {
            return None;
        }
        Some(ContextReading {
            call_id: format!("call-current-context-{}", self.run.request_id),
            content: outcome.content,
        })
    }

    async fn run_model_round(&mut self, round: usize, mode: RoundMode) -> ModelRoundOutcome {
        let preflight = CompactionTrigger {
            round: round,
            mode: mode,
            overflow_recovery: false,
        };
        if let Some(early) = self.ensure_compacted(preflight).await {
            return early;
        }
        match self.stream_single_round(round, mode).await {
            StreamAttempt::Completed(output) => ModelRoundOutcome::Completed(output),
            StreamAttempt::Cancelled(partial) => ModelRoundOutcome::Cancelled(partial),
            StreamAttempt::Failed(ProviderError::ContextExceeded) => {
                self.retry_after_overflow(round, mode).await
            }
            StreamAttempt::Failed(error) => {
                tracing::warn!(target: "ai", "provider error on round {round}: {error}");
                ModelRoundOutcome::Failed(ChatErrorKind::from(&error))
            }
        }
    }

    async fn retry_after_overflow(&mut self, round: usize, mode: RoundMode) -> ModelRoundOutcome {
        let recovery = CompactionTrigger {
            round: round,
            mode: mode,
            overflow_recovery: true,
        };
        if let Some(early) = self.ensure_compacted(recovery).await {
            return early;
        }
        match self.stream_single_round(round, mode).await {
            StreamAttempt::Completed(output) => ModelRoundOutcome::Completed(output),
            StreamAttempt::Cancelled(partial) => ModelRoundOutcome::Cancelled(partial),
            StreamAttempt::Failed(error) => {
                tracing::warn!(target: "ai", "provider error on round {round} retry: {error}");
                ModelRoundOutcome::Failed(ChatErrorKind::from(&error))
            }
        }
    }

    async fn ensure_compacted(&mut self, trigger: CompactionTrigger) -> Option<ModelRoundOutcome> {
        let before = self.compaction_state.transcript.current_evidence_size();
        let outcome = self.run_compaction(trigger).await;
        let evidence_replaced = self.compaction_state.transcript.current_evidence_size() < before;
        if evidence_replaced {
            self.hooks.on_evidence_replaced();
        }
        match outcome {
            CompactionOutcome::Ready => None,
            CompactionOutcome::Cancelled => Some(ModelRoundOutcome::Cancelled(None)),
            CompactionOutcome::Failed => {
                Some(ModelRoundOutcome::Failed(ChatErrorKind::ContextExceeded))
            }
        }
    }

    async fn run_compaction(&mut self, trigger: CompactionTrigger) -> CompactionOutcome {
        let tools = trigger.mode.offered_tools(&self.tool_definitions);
        let context = CompactionContext {
            provider: &self.provider,
            model: &self.chat_model,
            user_email: &self.account_email,
            base_system_prompt: &self.base_system_prompt,
            pinned: self.pinned_catalogue.as_ref(),
            tool_definitions: tools,
            references: &self.run.conversation.references,
            budgets: self.budgets,
            round: trigger.round,
            cancel: &self.run.cancel,
            cancel_notify: &self.run.cancel_notify,
            emitter: &self.emitter,
            part_counter: &self.part_counter,
        };
        match trigger.overflow_recovery {
            false => compact_to_fit(&context, &mut self.compaction_state).await,
            true => compact_for_overflow(&context, &mut self.compaction_state).await,
        }
    }

    async fn stream_single_round(&self, round: usize, mode: RoundMode) -> StreamAttempt {
        let messages = self.provider_messages();
        let tools = mode.offered_tools(&self.tool_definitions);
        let estimated_input_tokens = budget::estimate_request_tokens(&messages, tools);
        let partial_text = Arc::new(Mutex::new(String::new()));
        let mut tracker = self.new_delta_tracker(round, Arc::clone(&partial_text));
        let max_tokens = i64::try_from(self.budgets.reply_reserve).unwrap_or(i64::MAX);
        let request = RoundRequest {
            model: &self.chat_model,
            messages: messages,
            tools: tools,
            max_tokens: max_tokens,
            thinking: self.budgets.thinking,
            cancel: &self.run.cancel,
        };
        let stream_future = async {
            let mut on_delta = |delta: RoundDelta<'_>| tracker.on_delta(delta);
            let phase = mode.phase();
            self.emitter.emit(ChatEventPayload::ModelWaiting { round, phase });
            let result = self.provider.stream_round(request, &mut on_delta).await;
            (result, tracker)
        };
        let selected = tokio::select! {
            biased;
            () = wait_for_cancel(&self.run.cancel, &self.run.cancel_notify) => None,
            finished = stream_future => Some(finished),
        };
        let Some((result, mut finished_tracker)) = selected else {
            return StreamAttempt::Cancelled(read_partial_text(&partial_text));
        };
        match result {
            Ok(output) if output.cancelled || self.is_cancelled() => {
                StreamAttempt::Cancelled(non_empty_string(output.text))
            }
            Ok(output) => {
                finished_tracker.finish_round();
                self.emitter.emit(ChatEventPayload::ContextUsage {
                    input_tokens: output.prompt_tokens.unwrap_or(estimated_input_tokens),
                    context_window_tokens: self.budgets.context_window,
                    estimated: output.prompt_tokens.is_none(),
                });
                StreamAttempt::Completed(output)
            }
            Err(error) => StreamAttempt::Failed(error),
        }
    }

    fn provider_messages(&self) -> Value {
        self.compaction_state
            .transcript
            .to_provider_messages(ProviderMessagesInput {
                base_system_prompt: &self.base_system_prompt,
                summary: self.compaction_state.summary.as_deref(),
                pinned: self.pinned_catalogue.as_ref(),
            })
    }

    fn new_delta_tracker(
        &self,
        round: usize,
        partial_text: Arc<Mutex<String>>,
    ) -> RoundDeltaTracker<R> {
        RoundDeltaTracker {
            emitter: self.emitter.clone(),
            thinking: self.budgets.thinking,
            round: round,
            thinking_part_id: self.next_part_id("thinking"),
            text_part_id: self.next_part_id("text"),
            round_started_at: Utc::now(),
            thinking_started_at: None,
            thinking_finished: false,
            partial_text: partial_text,
        }
    }

    fn ensure_unique_call_ids(&mut self, calls: &mut [ToolCall]) {
        for call in calls {
            call.id = self.reserve_call_id(&call.id);
        }
    }

    fn reserve_call_id(&mut self, requested: &str) -> String {
        let mut candidate = requested.to_owned();
        while !self.call_ids.insert(candidate.clone()) {
            candidate = self.next_part_id("call");
        }
        candidate
    }

    async fn execute_round_tools(
        &mut self,
        round: usize,
        mut output: RoundOutput,
    ) -> Option<ExecutedRound> {
        self.ensure_unique_call_ids(&mut output.tool_calls);
        let prepared = ToolBatchBuilder::new(self, round).prepare_all(output.tool_calls);
        let executed_results = self.run_scheduled_batch(round, prepared.scheduled).await?;
        let mut results = prepared.immediate_results;
        if self.is_cancelled() {
            return None;
        }
        for completed in executed_results {
            results[completed.slot_index] = Some(completed.result);
        }
        let mut batch: Vec<_> = results.into_iter().flatten().collect();
        let decision = self.hooks.after_round(&mut batch);
        let ordered_results = batch.into_iter().map(|result| result.record).collect();
        let turn = TranscriptTurn::ToolRound {
            interim_text: non_empty_string(output.text),
            calls: prepared.call_records,
            results: ordered_results,
        };
        Some(ExecutedRound {
            turn: turn,
            decision: decision,
        })
    }

    async fn run_scheduled_batch(
        &self,
        round: usize,
        scheduled: Vec<ScheduledTool<R>>,
    ) -> Option<Vec<CompletedTool>> {
        if scheduled.is_empty() {
            return Some(Vec::new());
        }
        let emitter = self.emitter.clone();
        let timeout = self.limits.per_tool_timeout;
        let futures = scheduled.into_iter().map(|item| {
            run_scheduled_tool(ScheduledToolRun {
                round: round,
                scheduled: item,
                emitter: emitter.clone(),
                timeout: timeout,
            })
        });
        let joined = tokio::select! {
            biased;
            () = wait_for_cancel(&self.run.cancel, &self.run.cancel_notify) => return None,
            results = join_all(futures) => results,
        };
        if self.is_cancelled() {
            return None;
        }
        Some(joined)
    }

    fn build_tool_context(&self, result_char_cap: usize) -> ToolContext<R> {
        ToolContext {
            app: self.app.clone(),
            storage: self.service.storage(),
            service: self.service.clone(),
            account_id: self.run.account_id.clone(),
            account_email: self.account_email.clone(),
            open_thread_id: self.run.open_thread_id.clone(),
            references: self.run.conversation.references.clone(),
            result_char_cap: result_char_cap,
            pdf_timeout: self.limits.pdf_timeout,
            semantic_available: self.catalogue.semantic_available(),
            available_tools: self.catalogue.names(),
            cancel: Arc::clone(&self.run.cancel),
        }
    }

    fn record_visible_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.request_visible_text.is_empty() {
            self.request_visible_text.push('\n');
        }
        self.request_visible_text.push_str(text);
    }

    fn finish_answered(&mut self, outcome: ChatOutcome, final_round: usize) {
        let sources = self.build_sources();
        self.commit_state();
        self.emitter.emit(ChatEventPayload::Sources { sources: sources });
        self.emitter.emit_done(DoneEvent {
            outcome: outcome,
            final_round: final_round,
            error_kind: None,
        });
    }

    fn finish_stopped(&mut self, final_round: usize, partial_text: Option<String>) {
        if let Some(text) = partial_text.filter(|value| !value.is_empty()) {
            self.compaction_state
                .transcript
                .push_turn(TranscriptTurn::AssistantText { text: text });
        }
        let current_empty = self
            .compaction_state
            .transcript
            .current_exchange()
            .is_some_and(|exchange| exchange.turns.is_empty());
        if current_empty {
            self.compaction_state.transcript.pop_exchange();
        }
        self.commit_state();
        self.emitter.emit_done(DoneEvent {
            outcome: ChatOutcome::Stopped,
            final_round: final_round,
            error_kind: None,
        });
    }

    fn finish_failed(&mut self, final_round: usize, error_kind: ChatErrorKind) {
        self.compaction_state.transcript.pop_exchange();
        self.commit_state();
        self.emitter.emit_done(DoneEvent {
            outcome: ChatOutcome::Failed,
            final_round: final_round,
            error_kind: Some(error_kind),
        });
    }

    fn build_sources(&self) -> Vec<ChatSource> {
        let entries = match self
            .run
            .conversation
            .references
            .cited_entries(&self.request_visible_text)
        {
            Ok(list) => list,
            Err(error) => {
                tracing::warn!(target: "ai", "failed to read cited references: {error}");
                return Vec::new();
            }
        };
        entries.iter().map(ChatSource::from_reference).collect()
    }

    fn commit_state(&self) {
        let commit = ConversationCommit {
            request_id: self.run.request_id.clone(),
            transcript: self.compaction_state.transcript.clone(),
            pinned_catalogue: self.pinned_catalogue.clone(),
            summary: self.compaction_state.summary.clone(),
            system_prompt: self.base_system_prompt.clone(),
        };
        if let Err(error) = self.service.session().commit_conversation(commit) {
            tracing::warn!(target: "ai", "failed to commit session state: {error}");
        }
    }

    fn next_part_id(&self, prefix: &str) -> String {
        let next = self.part_counter.fetch_add(1, Ordering::SeqCst) + 1;
        format!("{prefix}-{next}")
    }

    fn is_cancelled(&self) -> bool {
        self.run.cancel.load(Ordering::SeqCst)
    }
}

struct ToolBatchBuilder<'a, R: Runtime> {
    runner: &'a HarnessRunner<R>,
    round: usize,
    base_context: ToolContext<R>,
}

impl<'a, R: Runtime> ToolBatchBuilder<'a, R> {
    fn new(runner: &'a HarnessRunner<R>, round: usize) -> Self {
        Self {
            runner: runner,
            round: round,
            base_context: runner.build_tool_context(runner.budgets.per_tool_result_char_cap),
        }
    }

    fn prepare_all(self, calls: Vec<ToolCall>) -> PreparedToolBatch<R> {
        let calls_in_round = calls.len();
        let now = Utc::now();
        let mut accepted: Vec<AcceptedCall> = Vec::new();
        let mut prepared_calls: Vec<PreparedCall<R>> = Vec::with_capacity(calls_in_round);
        for (position, call) in calls.into_iter().enumerate() {
            let admission = CallAdmission {
                position: position,
                now: now,
                earlier_in_round: &accepted,
            };
            let prepared = self.classify(call, admission);
            accepted.extend(prepared.accepted_call());
            prepared_calls.push(prepared);
        }
        for prepared in &prepared_calls {
            self.emit_started(prepared, calls_in_round);
        }
        for prepared in &prepared_calls {
            self.emit_immediate_finish(prepared);
        }
        self.into_batch(prepared_calls)
    }

    fn into_batch(self, prepared_calls: Vec<PreparedCall<R>>) -> PreparedToolBatch<R> {
        let mut batch = PreparedToolBatch {
            call_records: Vec::with_capacity(prepared_calls.len()),
            immediate_results: std::iter::repeat_with(|| None).take(prepared_calls.len()).collect(),
            scheduled: Vec::new(),
        };
        for (slot_index, prepared) in prepared_calls.into_iter().enumerate() {
            batch.call_records.push(prepared.record);
            match prepared.action {
                CallAction::Immediate(result) => batch.immediate_results[slot_index] = Some(result),
                CallAction::Run(task) => batch.scheduled.push(self.schedule(slot_index, task)),
            }
        }
        batch
    }

    fn schedule(&self, slot_index: usize, task: RunnableCall<R>) -> ScheduledTool<R> {
        ScheduledTool {
            slot_index: slot_index,
            call_id: task.call_id,
            tool_name: task.tool_name,
            tool: task.tool,
            input: task.input,
            context: self.base_context.clone(),
        }
    }

    fn classify(&self, call: ToolCall, admission: CallAdmission<'_>) -> PreparedCall<R> {
        let Some(tool) = self.runner.catalogue.get(&call.name) else {
            let outcome = unknown_tool_error(&call.name, &self.runner.catalogue.names());
            return fail_unparsed(call, outcome.content);
        };
        let canonical = match parse_safely(tool.as_ref(), &call.arguments) {
            Ok(parsed) => parsed,
            Err(problem) => return fail_unparsed(call, problem),
        };
        let target = display_target_safely(tool.as_ref(), &canonical, &self.base_context);
        let candidate = CandidateCall {
            tool: &call.name,
            input: &canonical,
            position: admission.position,
        };
        let decision = self.check_hooks(&candidate, admission);
        if let PreToolDecision::Deny(reason) = decision {
            return deny_call(call, DeniedCall {
                canonical: canonical,
                target: target,
                reason: reason,
            });
        }
        let record = ToolCallRecord {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            raw_arguments: call.arguments,
            canonical_key: Some(canonical.key.clone()),
            input_json: ensure_json_object(canonical.json.clone()),
        };
        PreparedCall {
            target: target,
            record: record,
            action: CallAction::Run(RunnableCall {
                call_id: call.id,
                tool_name: call.name,
                tool: tool,
                input: canonical,
            }),
        }
    }

    fn check_hooks(
        &self,
        candidate: &CandidateCall<'_>,
        admission: CallAdmission<'_>,
    ) -> PreToolDecision {
        let context = PreToolContext {
            transcript: &self.runner.compaction_state.transcript,
            catalogue_pinned: self.runner.pinned_catalogue.is_some(),
            earlier_in_round: admission.earlier_in_round,
            limits: &self.runner.limits,
            now: admission.now,
        };
        self.runner.hooks.before_call(candidate, &context)
    }

    fn emit_started(&self, prepared: &PreparedCall<R>, calls_in_round: usize) {
        self.runner.emitter.emit(ChatEventPayload::ToolCallStarted {
            call_id: prepared.record.call_id.clone(),
            round: self.round,
            calls_in_round: calls_in_round,
            tool: prepared.record.tool.clone(),
            target: prepared.target.clone(),
            input: prepared.record.input_json.clone(),
        });
    }

    fn emit_immediate_finish(&self, prepared: &PreparedCall<R>) {
        let CallAction::Immediate(result) = &prepared.action else {
            return;
        };
        let result = &result.record;
        self.runner
            .emitter
            .emit(ChatEventPayload::ToolCallFinished {
                call_id: result.call_id.clone(),
                round: self.round,
                outcome: ToolOutcomeStatus::Failed,
                count: None,
                preview: Vec::new(),
                more_count: 0,
                references: Vec::new(),
                error: Some(result.content.clone()),
                duration_millis: 0,
                catalogue: None,
            });
    }
}

fn fail_unparsed<R: Runtime>(call: ToolCall, error_content: String) -> PreparedCall<R> {
    let input_json = raw_args_as_object(&call.arguments);
    immediate_prepared(
        call,
        ImmediateFailure {
            target: None,
            canonical_key: None,
            input_json: input_json,
            error_content: error_content,
            observation: Observation::Failure,
        },
    )
}

struct CallAdmission<'a> {
    position: usize,
    now: DateTime<Utc>,
    earlier_in_round: &'a [AcceptedCall],
}

struct DeniedCall {
    canonical: CanonicalInput,
    target: Option<String>,
    reason: String,
}

fn deny_call<R: Runtime>(call: ToolCall, denied: DeniedCall) -> PreparedCall<R> {
    immediate_prepared(
        call,
        ImmediateFailure {
            target: denied.target,
            canonical_key: Some(denied.canonical.key),
            input_json: ensure_json_object(denied.canonical.json),
            error_content: denied.reason,
            observation: Observation::Denied,
        },
    )
}

struct ExecutedRound {
    turn: TranscriptTurn,
    decision: PostRoundDecision,
}

struct ImmediateFailure {
    observation: Observation,
    target: Option<String>,
    canonical_key: Option<String>,
    input_json: Value,
    error_content: String,
}

struct ListToolsResult {
    call_id: String,
    first_run: bool,
    previous_tools: Vec<String>,
    outcome: ToolOutcome,
    duration_millis: i64,
}

enum ModelRoundOutcome {
    Completed(RoundOutput),
    Cancelled(Option<String>),
    Failed(ChatErrorKind),
}

fn called_tools_anyway(outcome: &ModelRoundOutcome) -> bool {
    matches!(outcome, ModelRoundOutcome::Completed(output) if !output.tool_calls.is_empty())
}

enum StreamAttempt {
    Completed(RoundOutput),
    Cancelled(Option<String>),
    Failed(ProviderError),
}

struct RoundDeltaTracker<R: Runtime> {
    emitter: ChatEventEmitter<R>,
    thinking: Thinking,
    round: usize,
    thinking_part_id: String,
    text_part_id: String,
    round_started_at: DateTime<Utc>,
    thinking_started_at: Option<DateTime<Utc>>,
    thinking_finished: bool,
    partial_text: Arc<Mutex<String>>,
}

impl<R: Runtime> RoundDeltaTracker<R> {
    fn on_delta(&mut self, delta: RoundDelta<'_>) {
        match delta {
            RoundDelta::Thinking(text) => self.handle_thinking_delta(text),
            RoundDelta::Text(text) => self.handle_text_delta(text),
        }
    }

    fn handle_thinking_delta(&mut self, text: &str) {
        if !self.thinking.is_on() {
            return;
        }
        if text.is_empty() {
            return;
        }
        if self.thinking_started_at.is_none() {
            self.thinking_started_at = Some(Utc::now());
        }
        self.emitter.emit(ChatEventPayload::ThinkingDelta {
            part_id: self.thinking_part_id.clone(),
            round: self.round,
            text: text.to_owned(),
        });
    }

    fn handle_text_delta(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.close_thinking_before_output();
        if let Ok(mut buffer) = self.partial_text.lock() {
            buffer.push_str(text);
        }
        self.emitter.emit(ChatEventPayload::TextDelta {
            part_id: self.text_part_id.clone(),
            round: self.round,
            text: text.to_owned(),
        });
    }

    fn close_thinking_before_output(&mut self) {
        if !self.thinking.is_on() {
            return;
        }
        if self.thinking_finished {
            return;
        }
        if let Some(started_at) = self.thinking_started_at {
            self.thinking_finished = true;
            self.emitter.emit(ChatEventPayload::ThinkingFinished {
                part_id: self.thinking_part_id.clone(),
                round: self.round,
                duration_millis: elapsed_millis(started_at),
                returned: true,
            });
            return;
        }
        if self.round == 1 {
            self.thinking_finished = true;
            self.emitter.emit(ChatEventPayload::ThinkingFinished {
                part_id: self.thinking_part_id.clone(),
                round: self.round,
                duration_millis: elapsed_millis(self.round_started_at),
                returned: false,
            });
        }
    }

    fn finish_round(&mut self) {
        self.close_thinking_before_output();
    }
}

struct RunnableCall<R: Runtime> {
    call_id: String,
    tool_name: String,
    tool: Arc<dyn Tool<R>>,
    input: CanonicalInput,
}

enum CallAction<R: Runtime> {
    Immediate(BatchResult),
    Run(RunnableCall<R>),
}

struct PreparedCall<R: Runtime> {
    target: Option<String>,
    record: ToolCallRecord,
    action: CallAction<R>,
}

impl<R: Runtime> PreparedCall<R> {
    fn accepted_call(&self) -> Option<AcceptedCall> {
        let CallAction::Run(task) = &self.action else {
            return None;
        };
        Some(AcceptedCall {
            tool: task.tool_name.clone(),
            canonical_key: task.input.key.clone(),
        })
    }
}

struct ScheduledTool<R: Runtime> {
    slot_index: usize,
    call_id: String,
    tool_name: String,
    tool: Arc<dyn Tool<R>>,
    input: CanonicalInput,
    context: ToolContext<R>,
}

struct PreparedToolBatch<R: Runtime> {
    call_records: Vec<ToolCallRecord>,
    immediate_results: Vec<Option<BatchResult>>,
    scheduled: Vec<ScheduledTool<R>>,
}

struct ScheduledToolRun<R: Runtime> {
    round: usize,
    scheduled: ScheduledTool<R>,
    emitter: ChatEventEmitter<R>,
    timeout: std::time::Duration,
}

struct CompletedTool {
    slot_index: usize,
    result: BatchResult,
}

async fn run_scheduled_tool<R: Runtime>(task: ScheduledToolRun<R>) -> CompletedTool {
    let started_at = Utc::now();
    let search_arguments = match task.scheduled.tool_name.as_str() {
        SEARCH_MESSAGES_NAME => serde_json::from_value(task.scheduled.input.json.clone()).ok(),
        _ => None,
    };
    let canonical_key = task.scheduled.input.key.clone();
    let execution = execute_safely(
        task.scheduled.tool,
        task.scheduled.context,
        task.scheduled.input,
    );
    let (outcome, intact) = match tokio::time::timeout(task.timeout, execution).await {
        Ok(result) => (result, true),
        Err(_) => (
            timed_out_outcome(&task.scheduled.tool_name),
            false,
        ),
    };
    let duration_millis = elapsed_millis(started_at);
    let observation = Observation::executed(&task.scheduled.tool_name, search_arguments, &outcome);
    let preview: Vec<String> = outcome
        .display
        .preview
        .into_iter()
        .take(MAX_PREVIEW_LINES)
        .collect();
    task.emitter.emit(ChatEventPayload::ToolCallFinished {
        call_id: task.scheduled.call_id.clone(),
        round: task.round,
        outcome: outcome.status,
        count: outcome.display.count,
        preview: preview,
        more_count: outcome.display.more_count,
        references: outcome.display.references.newly_assigned,
        error: outcome.display.error,
        duration_millis: duration_millis,
        catalogue: outcome.display.catalogue,
    });
    let result = ToolResultRecord {
        call_id: task.scheduled.call_id,
        tool: task.scheduled.tool_name,
        canonical_key: Some(canonical_key),
        content: outcome.content,
        shown_references: outcome.display.references.shown,
        intact: intact,
    };
    CompletedTool {
        slot_index: task.scheduled.slot_index,
        result: BatchResult { record: result, observation: observation },
    }
}

fn immediate_prepared<R: Runtime>(call: ToolCall, failure: ImmediateFailure) -> PreparedCall<R> {
    let record = ToolCallRecord {
        call_id: call.id.clone(),
        tool: call.name.clone(),
        raw_arguments: call.arguments,
        canonical_key: failure.canonical_key.clone(),
        input_json: failure.input_json,
    };
    let result = ToolResultRecord {
        call_id: call.id,
        tool: call.name,
        canonical_key: failure.canonical_key,
        content: failure.error_content,
        shown_references: Vec::new(),
        intact: false,
    };
    PreparedCall {
        target: failure.target,
        record: record,
        action: CallAction::Immediate(BatchResult { record: result, observation: failure.observation }),
    }
}

fn timed_out_outcome(tool_name: &str) -> ToolOutcome {
    let message = format!("Tool {tool_name} timed out before finishing");
    ToolOutcome::failed(ToolFailure::public(message), None)
}

fn ensure_json_object(value: Value) -> Value {
    match value.is_object() {
        true => value,
        false => json!({}),
    }
}

fn raw_args_as_object(raw_arguments: &str) -> Value {
    serde_json::from_str::<Value>(raw_arguments)
        .map(ensure_json_object)
        .unwrap_or_else(|_| json!({}))
}

fn non_empty_string(text: String) -> Option<String> {
    match text.is_empty() {
        true => None,
        false => Some(text),
    }
}

fn read_partial_text(buffer: &Mutex<String>) -> Option<String> {
    buffer
        .lock()
        .ok()
        .and_then(|text| non_empty_string(text.clone()))
}
