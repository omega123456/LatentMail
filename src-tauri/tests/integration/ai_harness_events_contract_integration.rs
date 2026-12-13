use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use latentmail_lib::{
    ai::{
        commands::{
            SetAiContextWindowPayload, SetAiThinkingBudgetPayload, SetAiThinkingPayload,
            StartAiChatPayload,
        },
        harness::{
            budget::{
                answer_reserve_tokens, compaction_max_tokens, compaction_trigger_tokens,
                effective_thinking, estimate_definitions_tokens, estimate_request_tokens,
                fixed_overhead_tokens, per_tool_result_char_cap, reply_reserve_tokens,
                summary_word_budget, ContextBudgets, HarnessLimits,
                DEFAULT_MAX_CALLS_PER_ROUND, DEFAULT_ROUND_LIMIT,
            },
            events::{
                elapsed_millis, ChatError, ChatErrorKind, ChatEvent, ChatEventPayload, ChatOutcome,
                ChatSource, CompactionMode, CompactionScope, EventIdentity, ModelPhase,
            },
            prompt::{render_system_prompt, render_tool_reference, SystemPromptInput},
            references::ReferenceEntry,
            transcript::{PinnedCatalogue, ProviderMessagesInput, ToolCallRecord, ToolResultRecord, Transcript, TranscriptTurn},
        },
        provider::{ProviderError, Thinking, ToolDefinition},
        tools::{CatalogueDetail, ToolOutcomeStatus},
    },
    storage::{ThinkingLevel, MIN_CONTEXT_WINDOW_TOKENS},
};

const MEDIUM_THINKING: Thinking = Thinking {
    level: ThinkingLevel::Medium,
    budget_tokens: 4_096,
};
use serde_json::{json, Value};

fn sample_identity() -> EventIdentity {
    EventIdentity {
        request_id: "req-1".into(),
        session_id: "sess-1".into(),
        account_id: "acc-1".into(),
    }
}

fn json_keys(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .expect("event must be a JSON object")
        .keys()
        .cloned()
        .collect()
}

fn key_set(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|key| (*key).to_owned()).collect()
}

fn serialized_event(payload: ChatEventPayload) -> Value {
    serde_json::to_value(ChatEvent::new(&sample_identity(), payload)).unwrap()
}

#[test]
fn event_contract_serializes_started_thinking_and_text_kinds_with_exact_keys() {
    let started = serialized_event(ChatEventPayload::Started);
    assert_eq!(
        json_keys(&started),
        key_set(&["requestId", "sessionId", "accountId", "kind"])
    );
    assert_eq!(started["kind"], "started");
    assert_eq!(started["requestId"], "req-1");
    assert_eq!(started["sessionId"], "sess-1");
    assert_eq!(started["accountId"], "acc-1");

    let waiting = serialized_event(ChatEventPayload::ModelWaiting {
        round: 3,
        phase: ModelPhase::FinalAnswer,
    });
    assert_eq!(waiting, json!({
        "requestId": "req-1", "sessionId": "sess-1", "accountId": "acc-1",
        "kind": "modelWaiting", "round": 3, "phase": "finalAnswer"
    }));

    let thinking_delta = serialized_event(ChatEventPayload::ThinkingDelta {
        part_id: "thinking-1".into(),
        round: 1,
        text: "Checking mailbox".into(),
    });
    assert_eq!(
        json_keys(&thinking_delta),
        key_set(&["requestId", "sessionId", "accountId", "kind", "partId", "round", "text"])
    );
    assert_eq!(thinking_delta["kind"], "thinkingDelta");

    let thinking_finished = serialized_event(ChatEventPayload::ThinkingFinished {
        part_id: "thinking-1".into(),
        round: 1,
        duration_millis: 420,
        returned: false,
    });
    assert_eq!(
        json_keys(&thinking_finished),
        key_set(&[
            "requestId",
            "sessionId",
            "accountId",
            "kind",
            "partId",
            "round",
            "durationMillis",
            "returned",
        ])
    );
    assert_eq!(thinking_finished["kind"], "thinkingFinished");
    assert_eq!(thinking_finished["returned"], false);

    let text_delta = serialized_event(ChatEventPayload::TextDelta {
        part_id: "text-2".into(),
        round: 1,
        text: "Hello".into(),
    });
    assert_eq!(
        json_keys(&text_delta),
        key_set(&["requestId", "sessionId", "accountId", "kind", "partId", "round", "text"])
    );
    assert_eq!(text_delta["kind"], "textDelta");
}

#[test]
fn event_contract_serializes_tool_call_and_compaction_kinds_with_exact_keys() {
    assert_tool_call_started_shape();
    assert_tool_call_finished_shape();
    assert_compaction_event_shapes();
}

fn assert_tool_call_started_shape() {
    let tool_started = serialized_event(ChatEventPayload::ToolCallStarted {
        call_id: "call-1".into(),
        round: 1,
        calls_in_round: 2,
        tool: "search_messages".into(),
        target: Some("invoice".into()),
        input: json!({"query": "invoice"}),
    });
    assert_eq!(
        json_keys(&tool_started),
        key_set(&[
            "requestId",
            "sessionId",
            "accountId",
            "kind",
            "callId",
            "round",
            "callsInRound",
            "tool",
            "target",
            "input",
        ])
    );
    assert_eq!(tool_started["kind"], "toolCallStarted");
    assert_eq!(tool_started["callsInRound"], 2);
}

fn assert_tool_call_finished_shape() {
    let tool_finished = serialized_event(ChatEventPayload::ToolCallFinished {
        call_id: "call-1".into(),
        round: 0,
        outcome: ToolOutcomeStatus::Done,
        count: Some(2),
        preview: vec!["[1] row".into()],
        more_count: 1,
        references: vec![1, 2],
        error: None,
        duration_millis: 15,
        catalogue: Some(CatalogueDetail {
            tool_names: vec!["search_messages".into()],
            added: vec!["semantic_search".into()],
            removed: vec![],
            first_run: false,
        }),
    });
    assert_eq!(
        json_keys(&tool_finished),
        key_set(&[
            "requestId",
            "sessionId",
            "accountId",
            "kind",
            "callId",
            "round",
            "outcome",
            "count",
            "preview",
            "moreCount",
            "references",
            "error",
            "durationMillis",
            "catalogue",
        ])
    );
    assert_eq!(tool_finished["kind"], "toolCallFinished");
    assert_eq!(tool_finished["outcome"], "done");
    assert_eq!(
        json_keys(&tool_finished["catalogue"]),
        key_set(&["toolNames", "added", "removed", "firstRun"])
    );
}

fn assert_compaction_event_shapes() {
    let compaction_started = serialized_event(ChatEventPayload::CompactionStarted {
        part_id: "compaction-1".into(),
        scope: CompactionScope::EarlierQuestions,
        round: None,
    });
    assert_eq!(
        json_keys(&compaction_started),
        key_set(&["requestId", "sessionId", "accountId", "kind", "partId", "scope", "round"])
    );
    assert_eq!(compaction_started["kind"], "compactionStarted");
    assert_eq!(compaction_started["scope"], "earlierQuestions");
    assert!(compaction_started["round"].is_null());

    let current_scope = serialized_event(ChatEventPayload::CompactionStarted {
        part_id: "compaction-2".into(),
        scope: CompactionScope::CurrentQuestion,
        round: Some(4),
    });
    assert_eq!(current_scope["scope"], "currentQuestion");
    assert_eq!(current_scope["round"], 4);

    for (mode, expected) in [
        (CompactionMode::Summarised, "summarised"),
        (CompactionMode::Fallback, "fallback"),
        (CompactionMode::Failed, "failed"),
    ] {
        let finished = serialized_event(ChatEventPayload::CompactionFinished {
            part_id: "compaction-1".into(),
            mode: mode,
            messages_before: 14,
            messages_after: 1,
            summary: Some("summary".into()),
            folds_earlier_summary: true,
        });
        assert_eq!(
            json_keys(&finished),
            key_set(&[
                "requestId",
                "sessionId",
                "accountId",
                "kind",
                "partId",
                "mode",
                "messagesBefore",
                "messagesAfter",
                "summary",
                "foldsEarlierSummary",
            ])
        );
        assert_eq!(finished["kind"], "compactionFinished");
        assert_eq!(finished["mode"], expected);
    }
}

#[test]
fn event_contract_serializes_sources_done_outcomes_and_all_error_kinds() {
    let sent_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let named_source = ChatSource::from_reference(&ReferenceEntry {
        reference: 5,
        message_id: "msg-5".into(),
        thread_id: "thr-5".into(),
        sender: "Northgrid Energy <billing@northgrid.co.uk>".into(),
        subject: "Your November bill".into(),
        sent_at: sent_at.timestamp(),
    });
    assert_eq!(named_source.sender_name, "Northgrid Energy");
    assert_eq!(named_source.sender_address, "billing@northgrid.co.uk");
    assert_eq!(named_source.sent_at_millis, sent_at.timestamp_millis());

    let bare_source = ChatSource::from_reference(&ReferenceEntry {
        reference: 6,
        message_id: "msg-6".into(),
        thread_id: "thr-6".into(),
        sender: "plain@example.com".into(),
        subject: "Plain".into(),
        sent_at: 0,
    });
    assert_eq!(bare_source.sender_name, "");
    assert_eq!(bare_source.sender_address, "plain@example.com");

    let empty_source = ChatSource::from_reference(&ReferenceEntry {
        reference: 7,
        message_id: "msg-7".into(),
        thread_id: "thr-7".into(),
        sender: String::new(),
        subject: "Empty".into(),
        sent_at: 0,
    });
    assert_eq!(empty_source.sender_name, "");
    assert_eq!(empty_source.sender_address, "");

    let sources = serialized_event(ChatEventPayload::Sources {
        sources: vec![named_source],
    });
    assert_eq!(
        json_keys(&sources),
        key_set(&["requestId", "sessionId", "accountId", "kind", "sources"])
    );
    assert_eq!(sources["kind"], "sources");
    assert_eq!(
        json_keys(&sources["sources"][0]),
        key_set(&[
            "reference",
            "senderName",
            "senderAddress",
            "subject",
            "sentAtMillis",
            "messageId",
            "threadId",
        ])
    );

    assert_done_outcomes_and_errors();
}

fn assert_done_outcomes_and_errors() {
    for (outcome, expected) in [
        (ChatOutcome::Complete, "complete"),
        (ChatOutcome::Stopped, "stopped"),
        (ChatOutcome::Failed, "failed"),
        (ChatOutcome::RoundLimit, "roundLimit"),
        (ChatOutcome::SearchStalled, "searchStalled"),
    ] {
        let done = serialized_event(ChatEventPayload::Done {
            outcome: outcome,
            final_round: 2,
            error: None,
        });
        assert_eq!(
            json_keys(&done),
            key_set(&[
                "requestId",
                "sessionId",
                "accountId",
                "kind",
                "outcome",
                "finalRound",
                "error",
            ])
        );
        assert_eq!(done["kind"], "done");
        assert_eq!(done["outcome"], expected);
        assert!(done["error"].is_null());
    }

    let error_cases = [
        (ProviderError::Transport, "providerUnreachable"),
        (ProviderError::Authentication, "authentication"),
        (ProviderError::RateLimited, "rateLimited"),
        (ProviderError::Server, "providerError"),
        (ProviderError::Response, "invalidResponse"),
        (ProviderError::ToolsUnsupported, "toolsUnsupported"),
        (ProviderError::ContextExceeded, "contextExceeded"),
        (ProviderError::ReasoningBudget, "reasoningBudget"),
    ];
    for (provider_error, expected_kind) in error_cases {
        let mapped = ChatErrorKind::from(&provider_error);
        let done = serialized_event(ChatEventPayload::Done {
            outcome: ChatOutcome::Failed,
            final_round: 1,
            error: Some(ChatError { kind: mapped }),
        });
        assert_eq!(done["error"], json!({"kind": expected_kind}));
    }
    assert!(elapsed_millis(Utc::now()) >= 0);
}

#[test]
fn command_payloads_deserialize_exact_camel_case_contract() {
    let with_thread: StartAiChatPayload = serde_json::from_value(json!({
        "accountId": "acc-1",
        "sessionId": "sess-1",
        "question": "Summarise this thread",
        "openThreadId": "thread-7",
        "thinkingOverride": "high",
    }))
    .unwrap();
    assert_eq!(with_thread.account_id, "acc-1");
    assert_eq!(with_thread.session_id, "sess-1");
    assert_eq!(with_thread.question, "Summarise this thread");
    assert_eq!(with_thread.open_thread_id.as_deref(), Some("thread-7"));
    assert_eq!(with_thread.thinking_override, Some(ThinkingLevel::High));

    let without_thread: StartAiChatPayload = serde_json::from_value(json!({
        "accountId": "acc-1",
        "sessionId": "sess-1",
        "question": "Latest bill?",
    }))
    .unwrap();
    assert!(without_thread.open_thread_id.is_none());
    assert_eq!(without_thread.thinking_override, None);

    let thinking: SetAiThinkingPayload = serde_json::from_value(json!({
        "accountId": "acc-1",
        "level": "low",
    }))
    .unwrap();
    assert_eq!(thinking.level, ThinkingLevel::Low);

    let unknown_level = serde_json::from_value::<SetAiThinkingPayload>(json!({
        "accountId": "acc-1",
        "level": "extreme",
    }));
    assert!(unknown_level.is_err());

    let budget: SetAiThinkingBudgetPayload = serde_json::from_value(json!({
        "accountId": "acc-1",
        "tokens": 8_192,
    }))
    .unwrap();
    assert_eq!(budget.tokens, Some(8_192));

    let cleared_budget: SetAiThinkingBudgetPayload = serde_json::from_value(json!({
        "accountId": "acc-1",
        "tokens": null,
    }))
    .unwrap();
    assert_eq!(cleared_budget.tokens, None);

    let extra_high: SetAiThinkingPayload = serde_json::from_value(json!({
        "accountId": "acc-1",
        "level": "xhigh",
    }))
    .unwrap();
    assert_eq!(extra_high.level, ThinkingLevel::Xhigh);

    let window: SetAiContextWindowPayload = serde_json::from_value(json!({
        "accountId": "acc-1",
        "tokens": 65_536,
    }))
    .unwrap();
    assert_eq!(window.tokens, 65_536);
}

#[test]
fn derived_budgets_match_specification_and_five_capped_results_fit_16k_with_thinking_on() {
    assert_eq!(reply_reserve_tokens(16_384, Thinking::OFF), 2_048);
    assert_eq!(reply_reserve_tokens(16_384, MEDIUM_THINKING), 6_144);
    assert_eq!(reply_reserve_tokens(32_768, Thinking::OFF), 4_096);
    assert_eq!(reply_reserve_tokens(32_768, MEDIUM_THINKING), 8_192);
    assert_eq!(reply_reserve_tokens(262_144, Thinking::OFF), 16_384);
    assert_eq!(reply_reserve_tokens(262_144, MEDIUM_THINKING), 20_480);
    assert_eq!(answer_reserve_tokens(262_144), 16_384);
    assert_eq!(summary_word_budget(16_384), 950);
    assert_eq!(summary_word_budget(32_768), 1_950);
    assert_eq!(compaction_max_tokens(32_768), 3_250);
    assert_eq!(compaction_trigger_tokens(16_384, MEDIUM_THINKING), 10_240);
    assert_eq!(estimate_definitions_tokens(&[]), 0);

    let limits = HarnessLimits::default();
    assert_eq!(limits.round_limit, DEFAULT_ROUND_LIMIT);
    assert_eq!(limits.max_calls_per_round, DEFAULT_MAX_CALLS_PER_ROUND);
    assert_eq!(
        limits.per_tool_timeout,
        chrono::Duration::seconds(30).to_std().unwrap()
    );
    assert_eq!(
        limits.pdf_timeout,
        chrono::Duration::seconds(15).to_std().unwrap()
    );

    assert_five_capped_results_fit_minimum_window();
}

#[test]
fn thinking_budget_is_capped_at_a_quarter_of_the_window_and_dropped_when_thinking_is_off() {
    let oversized = Thinking {
        level: ThinkingLevel::High,
        budget_tokens: 100_000,
    };
    assert_eq!(
        effective_thinking(32_768, oversized),
        Thinking {
            level: ThinkingLevel::High,
            budget_tokens: 8_192,
        }
    );
    assert_eq!(reply_reserve_tokens(32_768, oversized), 12_288);
    assert_eq!(effective_thinking(32_768, MEDIUM_THINKING), MEDIUM_THINKING);

    let none_with_budget = Thinking {
        level: ThinkingLevel::None,
        budget_tokens: 9_999,
    };
    assert_eq!(effective_thinking(32_768, none_with_budget), Thinking::OFF);
    assert_eq!(reply_reserve_tokens(32_768, none_with_budget), 4_096);

    let budgets = ContextBudgets::derive(32_768, oversized, 0);
    assert_eq!(budgets.thinking.budget_tokens, 8_192);
    assert_eq!(budgets.reply_reserve, 12_288);
    assert!(budgets.thinking.budget_tokens < budgets.reply_reserve);
}

fn assert_five_capped_results_fit_minimum_window() {
    let min_window = usize::try_from(MIN_CONTEXT_WINDOW_TOKENS).unwrap();
    let system_prompt = render_system_prompt(&SystemPromptInput {
        user_email: "user@example.com",
        round_limit: DEFAULT_ROUND_LIMIT,
    });
    let tool_reference = render_tool_reference(true);
    let definitions = sample_ten_tool_definitions();
    let fixed_overhead = fixed_overhead_tokens(&system_prompt, &tool_reference, &definitions);
    let budgets = ContextBudgets::derive(min_window, MEDIUM_THINKING, fixed_overhead);
    assert_eq!(
        budgets.per_tool_result_char_cap,
        per_tool_result_char_cap(min_window, MEDIUM_THINKING, fixed_overhead)
    );
    assert!(budgets.per_tool_result_char_cap > 0);

    let transcript = build_five_capped_results_transcript(budgets.per_tool_result_char_cap);
    let pinned = PinnedCatalogue {
        fingerprint: "all-10".into(),
        call_id: "call-list-tools-1".into(),
        result_text: tool_reference,
        model_tool_names: definitions.iter().map(|def| def.name.clone()).collect(),
    };
    let messages = transcript.to_provider_messages(ProviderMessagesInput {
        base_system_prompt: &system_prompt,
        summary: None,
        pinned: Some(&pinned),
    });
    let total_tokens = estimate_request_tokens(&messages, Some(&definitions));
    assert!(
        total_tokens + budgets.reply_reserve <= min_window,
        "expected {total_tokens} + {} <= {min_window}",
        budgets.reply_reserve
    );
}

fn build_five_capped_results_transcript(char_cap: usize) -> Transcript {
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only("How much was my last electricity bill?"));
    let capped_payload = "x".repeat(char_cap);
    let mut calls = Vec::new();
    let mut results = Vec::new();
    for slot in 0..DEFAULT_MAX_CALLS_PER_ROUND {
        let call_id = format!("call-{slot}");
        calls.push(ToolCallRecord {
            call_id: call_id.clone(),
            tool: "read_message".into(),
            raw_arguments: format!("{{\"ref\":{}}}", slot + 1),
            canonical_key: Some(format!("{{\"ref\":{}}}", slot + 1)),
            input_json: json!({"ref": slot + 1}),
        });
        results.push(ToolResultRecord {
            call_id: call_id,
            tool: "read_message".into(),
            canonical_key: Some(format!("{{\"ref\":{}}}", slot + 1)),
            content: capped_payload.clone(),
            shown_references: vec![slot + 1],
            intact: true,
        });
    }
    transcript.push_turn(TranscriptTurn::ToolRound {
        interim_text: None,
        calls: calls,
        results: results,
    });
    transcript
}

fn sample_ten_tool_definitions() -> Vec<ToolDefinition> {
    let names = [
        "list_tools",
        "current_view",
        "mailbox_overview",
        "list_labels",
        "lookup_contacts",
        "search_messages",
        "semantic_search",
        "read_message",
        "read_thread",
        "read_attachment",
    ];
    names
        .iter()
        .map(|name| ToolDefinition {
            name: (*name).to_owned(),
            description: "Read-only mailbox inspection tool.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search expression." },
                    "offset": { "type": "integer", "description": "Results to skip." }
                }
            }),
        })
        .collect()
}
