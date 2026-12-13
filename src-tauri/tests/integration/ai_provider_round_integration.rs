use std::sync::atomic::{AtomicBool, Ordering};

use latentmail_lib::{
    ai::provider::{
        reasoning_on_fields, Provider, ProviderError, RoundDelta, RoundRequest, Thinking, ToolCall,
        ToolDefinition,
    },
    storage::ThinkingLevel,
};
use serde_json::json;
use wiremock::{
    matchers::{body_partial_json, method, path},
    Mock, MockServer, ResponseTemplate,
};

fn sse_response(frames: &[serde_json::Value]) -> ResponseTemplate {
    let mut body = String::new();
    for frame in frames {
        body.push_str("data: ");
        body.push_str(&frame.to_string());
        body.push_str("\n\n");
    }
    body.push_str("data: [DONE]\n\n");
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

fn sample_tools() -> Vec<ToolDefinition> {
    vec![ToolDefinition {
        name: "search_messages".into(),
        description: "Search emails.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "Gmail search query"}
            }
        }),
    }]
}

fn collect_text_delta(target: &mut String, delta: RoundDelta<'_>) {
    if let RoundDelta::Text(chunk) = delta {
        target.push_str(chunk);
    }
}

fn ignore_delta(_delta: RoundDelta<'_>) {}

const MEDIUM_THINKING: Thinking = Thinking {
    level: ThinkingLevel::Medium,
    budget_tokens: 2_048,
};

const REASONING_OFF_KEYS: [&str; 10] = [
    "reasoning_effort",
    "reasoning",
    "thinking",
    "enable_thinking",
    "think",
    "thinking_budget",
    "reasoning_budget",
    "thinking_budget_tokens",
    "chat_template_kwargs",
    "google",
];

fn native_fragment_frames() -> Vec<serde_json::Value> {
    vec![
        json!({
            "choices": [{
                "delta": {
                    "content": "Checking your bills.",
                    "tool_calls": [{
                        "index": 0,
                        "id": "call_a",
                        "type": "function",
                        "function": {"name": "search_messages", "arguments": "{\"query\":"}
                    }]
                }
            }]
        }),
        json!({
            "choices": [{
                "delta": {
                    "tool_calls": [
                        {"index": 0, "function": {"arguments": "\"electricity\"}"}},
                        {"index": 1, "id": "call_b", "type": "function", "function": {"name": "list_labels", "arguments": "{}"}}
                    ]
                },
                "finish_reason": "tool_calls"
            }]
        }),
    ]
}

async fn assert_thinking_off_tools_request(server: &MockServer) {
    let sent = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert!(body.get("tools").is_some());
    assert!(body.get("tool_choice").is_none());
    assert!(body.get("parallel_tool_calls").is_none());
    assert_eq!(body["max_tokens"], 4096);
    for key in REASONING_OFF_KEYS {
        assert!(body.get(key).is_some(), "{key} must be sent when Thinking is off");
    }
}

#[tokio::test]
async fn streamed_round_accumulates_native_tool_calls_across_fragments_and_sends_only_tools_field()
{
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&native_fragment_frames()))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let tools = sample_tools();
    let mut visible = String::new();
    let mut thinking = String::new();
    let output = provider
        .stream_round(
            RoundRequest {
                model: "qwen3",
                messages: json!([{"role": "user", "content": "bills?"}]),
                tools: Some(&tools),
                max_tokens: 4096,
                thinking: Thinking::OFF,
                cancel: &cancel,
            },
            &mut |delta| match delta {
                RoundDelta::Text(chunk) => visible.push_str(chunk),
                RoundDelta::Thinking(chunk) => thinking.push_str(chunk),
            },
        )
        .await
        .unwrap();

    assert_eq!(visible, "Checking your bills.");
    assert!(thinking.is_empty());
    assert_eq!(output.text, "Checking your bills.");
    assert!(!output.reasoned && !output.cancelled);
    assert_eq!(output.finish_reason.as_deref(), Some("tool_calls"));
    assert_eq!(
        output.tool_calls,
        vec![
            ToolCall { id: "call_a".into(), name: "search_messages".into(), arguments: "{\"query\":\"electricity\"}".into() },
            ToolCall { id: "call_b".into(), name: "list_labels".into(), arguments: "{}".into() },
        ]
    );
    assert_thinking_off_tools_request(&server).await;
}

fn tolerant_fragment_frames() -> Vec<serde_json::Value> {
    vec![
        json!({"choices": [{"delta": {"tool_calls": [{"id": "call_repeat", "function": {"name": "search_messages", "arguments": "{\"query\":"}}]}}]}),
        json!({"choices": [{"delta": {"tool_calls": [{"id": "call_repeat", "function": {"name": "search_messages", "arguments": "\"tax\"}"}}]}}]}),
        json!({"choices": [{"delta": {"tool_calls": [{"function": {"name": "read_message", "arguments": {"ref": 7}}}]}, "finish_reason": "tool_calls"}]}),
    ]
}

#[tokio::test]
async fn native_tool_call_accumulator_tolerates_missing_index_repeated_id_and_whole_argument_chunks(
) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&tolerant_fragment_frames()))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let tools = sample_tools();
    let output = provider
        .stream_round(
            RoundRequest {
                model: "ollama",
                messages: json!([]),
                tools: Some(&tools),
                max_tokens: 2048,
                thinking: MEDIUM_THINKING,
                cancel: &cancel,
            },
            &mut ignore_delta,
        )
        .await
        .unwrap();

    assert_eq!(
        output.tool_calls,
        vec![
            ToolCall { id: "call_repeat".into(), name: "search_messages".into(), arguments: "{\"query\":\"tax\"}".into() },
            ToolCall { id: "call_2".into(), name: "read_message".into(), arguments: "{\"ref\":7}".into() },
        ]
    );
}

#[tokio::test]
async fn hermes_tool_call_blocks_split_across_chunks_become_tool_calls_and_never_leak_into_visible_text(
) {
    let server = MockServer::start().await;
    let chunks = [
        "Looking now. <to",
        "ol_call>{\"name\":\"search_messages\",",
        "\"arguments\":{\"query\":\"invoice\"}}</to",
        "ol_call>\n<tool_call>{\"name\":\"list_labels\"}</tool_call> Done.",
    ];
    let frames: Vec<_> = chunks
        .iter()
        .map(|piece| json!({"choices": [{"delta": {"content": piece}}]}))
        .collect();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&frames))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let tools = sample_tools();
    let mut streamed_text = String::new();
    let output = provider
        .stream_round(
            RoundRequest {
                model: "qwen",
                messages: json!([]),
                tools: Some(&tools),
                max_tokens: 2048,
                thinking: Thinking::OFF,
                cancel: &cancel,
            },
            &mut |delta| collect_text_delta(&mut streamed_text, delta),
        )
        .await
        .unwrap();

    assert_eq!(streamed_text, "Looking now. \n Done.");
    assert_eq!(output.text, "Looking now. \n Done.");
    assert!(!output.text.contains("<tool_call>"));
    assert!(!output.text.contains("</tool_call>"));
    assert_eq!(
        output.tool_calls,
        vec![
            ToolCall {
                id: "call_text_1".into(),
                name: "search_messages".into(),
                arguments: "{\"query\":\"invoice\"}".into(),
            },
            ToolCall {
                id: "call_text_2".into(),
                name: "list_labels".into(),
                arguments: "{}".into(),
            },
        ]
    );
}

#[tokio::test]
async fn thinking_on_sends_the_level_and_budget_and_routes_both_structured_and_tagged_reasoning() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {"reasoning": "Step 1. ", "reasoning_content": "Step 1. "}}]}),
            json!({"choices": [{"delta": {"reasoning_content": "Step 2. "}}]}),
            json!({"choices": [{"delta": {"content": "<th"}}]}),
            json!({"choices": [{"delta": {"content": "ink>Ignore <tool_call>{\"name\":\"nope\"}</tool_call></thi"}}]}),
            json!({"choices": [{"delta": {"content": "nk>Final answer."}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
        ]))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let mut text = String::new();
    let mut thinking = String::new();
    let output = provider
        .stream_round(
            RoundRequest {
                model: "qwen3",
                messages: json!([]),
                tools: None,
                max_tokens: 8192,
                thinking: MEDIUM_THINKING,
                cancel: &cancel,
            },
            &mut |delta| match delta {
                RoundDelta::Text(chunk) => text.push_str(chunk),
                RoundDelta::Thinking(chunk) => thinking.push_str(chunk),
            },
        )
        .await
        .unwrap();

    assert_eq!(text, "Final answer.");
    assert_eq!(
        thinking,
        "Step 1. Step 2. Ignore <tool_call>{\"name\":\"nope\"}</tool_call>"
    );
    assert!(output.reasoned);
    assert!(output.tool_calls.is_empty());
    assert_eq!(output.finish_reason.as_deref(), Some("stop"));

    let sent = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert!(body.get("tools").is_none());
    assert_full_medium_thinking_body(&body);
}

fn assert_full_medium_thinking_body(body: &serde_json::Value) {
    for key in REASONING_OFF_KEYS {
        assert!(body.get(key).is_some(), "{key} must carry the level or budget when Thinking is on");
    }
    assert_eq!(body["reasoning_effort"], "medium");
    assert_eq!(body["reasoning"], json!({"enabled": true, "effort": "medium"}));
    assert_eq!(body["thinking"], json!({"type": "enabled", "budget_tokens": 2_048}));
    assert_eq!(body["enable_thinking"], true);
    assert_eq!(body["think"], true);
    assert_eq!(body["thinking_budget"], 2_048);
    assert_eq!(body["reasoning_budget"], 2_048);
    assert_eq!(body["thinking_budget_tokens"], 2_048);
    assert_eq!(
        body["chat_template_kwargs"],
        json!({"enable_thinking": true, "thinking": true, "reasoning_effort": "medium"})
    );
    assert_eq!(
        body["google"],
        json!({"thinking_config": {"thinking_budget": 2_048, "include_thoughts": true}})
    );
}

#[tokio::test]
async fn thinking_mode_off_discards_reasoning_deltas_and_detects_reasoning_budget_exhaustion() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {"reasoning": "hidden"}}]}),
            json!({"choices": [{"delta": {"content": "<reasoning>also hidden</reasoning>Visible"}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {"content": "<think>ran out of room"}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "length"}]}),
        ]))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let mut text = String::new();
    let mut thinking = String::new();
    let first = provider
        .stream_round(
            RoundRequest {
                model: "qwen3",
                messages: json!([]),
                tools: None,
                max_tokens: 1024,
                thinking: Thinking::OFF,
                cancel: &cancel,
            },
            &mut |delta| match delta {
                RoundDelta::Text(chunk) => text.push_str(chunk),
                RoundDelta::Thinking(chunk) => thinking.push_str(chunk),
            },
        )
        .await
        .unwrap();
    assert_eq!(text, "Visible");
    assert!(thinking.is_empty());
    assert!(first.reasoned);

    let budget_error = provider
        .stream_round(
            RoundRequest {
                model: "qwen3",
                messages: json!([]),
                tools: None,
                max_tokens: 1024,
                thinking: Thinking::OFF,
                cancel: &cancel,
            },
            &mut |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(budget_error, ProviderError::ReasoningBudget);
}

#[tokio::test]
async fn context_exceeded_400_is_classified_immediately_without_walking_the_ladder_and_outranks_tool_markers(
) {
    let markers = [
        "Maximum context length exceeded (even for tool calls)",
        "error: context_length_exceeded",
        "exceeds the context size for n_ctx",
        "input has too many tokens for this context window",
    ];
    for message in markers {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(400).set_body_string(message))
            .mount(&server)
            .await;
        let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
        let cancel = AtomicBool::new(false);
        let tools = sample_tools();
        let error = provider
            .stream_round(
                RoundRequest {
                    model: "small",
                    messages: json!([]),
                    tools: Some(&tools),
                    max_tokens: 1024,
                    thinking: Thinking::OFF,
                    cancel: &cancel,
                },
                &mut ignore_delta,
            )
            .await
            .unwrap_err();
        assert_eq!(error, ProviderError::ContextExceeded, "marker: {message}");
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            1,
            "context exceeded must never walk the reasoning ladder"
        );
    }
}

struct BadRequestCase<'a> {
    response_body: &'a str,
    tools: Option<&'a [ToolDefinition]>,
    thinking: Thinking,
    expected_error: ProviderError,
    expected_attempts: usize,
}

async fn assert_400_classification(case: BadRequestCase<'_>) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(400).set_body_string(case.response_body))
        .mount(&server)
        .await;
    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let actual = provider
        .stream_round(
            RoundRequest {
                model: "plain",
                messages: json!([]),
                tools: case.tools,
                max_tokens: 1024,
                thinking: case.thinking,
                cancel: &cancel,
            },
            &mut ignore_delta,
        )
        .await
        .unwrap_err();
    assert_eq!(actual, case.expected_error);
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        case.expected_attempts
    );
}

#[tokio::test]
async fn tools_unsupported_400_walks_the_active_ladder_and_requires_tools_in_request() {
    let tools = sample_tools();
    assert_400_classification(BadRequestCase {
        response_body: "This model does not support tool calling",
        tools: Some(&tools),
        thinking: MEDIUM_THINKING,
        expected_error: ProviderError::ToolsUnsupported,
        expected_attempts: 3,
    })
    .await;
    assert_400_classification(BadRequestCase {
        response_body: "function_call is not supported",
        tools: Some(&tools),
        thinking: Thinking::OFF,
        expected_error: ProviderError::ToolsUnsupported,
        expected_attempts: 4,
    })
    .await;
    assert_400_classification(BadRequestCase {
        response_body: "tool parameter rejected",
        tools: None,
        thinking: MEDIUM_THINKING,
        expected_error: ProviderError::Response,
        expected_attempts: 3,
    })
    .await;
}

#[tokio::test]
async fn thinking_on_and_off_rounds_step_down_their_own_sticky_ladders_independently() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({"reasoning_effort": "low"})))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}),
        ]))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(400).set_body_string("bad field"))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    assert!(stream_plain_round(&provider, MEDIUM_THINKING).await.is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), 3);

    let off_text = stream_plain_round(&provider, Thinking::OFF).await.unwrap();
    assert_eq!(off_text, "ok");
    assert_eq!(server.received_requests().await.unwrap().len(), 6);

    assert!(stream_plain_round(&provider, MEDIUM_THINKING).await.is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), 7);
    let sticky_off_text = stream_plain_round(&provider, Thinking::OFF).await.unwrap();
    assert_eq!(sticky_off_text, "ok");
    assert_eq!(server.received_requests().await.unwrap().len(), 8);

    let bodies = received_bodies(&server).await;
    assert_eq!(bodies[0]["reasoning_effort"], "medium");
    assert!(bodies[0].get("thinking").is_some());
    assert_eq!(bodies[1]["reasoning_effort"], "medium");
    assert!(bodies[1].get("thinking").is_none());
    assert!(bodies[2].get("reasoning_effort").is_none());
    assert_eq!(bodies[3]["reasoning_effort"], "none");
    assert!(bodies[6].get("reasoning_effort").is_none());
}

#[tokio::test]
async fn thinking_on_steps_down_to_the_effort_alone_when_the_budget_keys_are_rejected() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({"thinking": {"type": "enabled"}})))
        .respond_with(ResponseTemplate::new(400).set_body_string("unrecognized request argument"))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}),
        ]))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let high = Thinking {
        level: ThinkingLevel::High,
        budget_tokens: 4_096,
    };
    assert_eq!(stream_plain_round(&provider, high).await.unwrap(), "ok");
    assert_eq!(stream_plain_round(&provider, high).await.unwrap(), "ok");

    let bodies = received_bodies(&server).await;
    assert_eq!(bodies.len(), 3);
    assert_eq!(bodies[0]["thinking"]["budget_tokens"], 4_096);
    for body in &bodies[1..] {
        assert_effort_only_body(body, "high");
    }
}

fn assert_effort_only_body(body: &serde_json::Value, effort: &str) {
    assert_eq!(body["reasoning_effort"], effort);
    for key in REASONING_OFF_KEYS.iter().skip(1) {
        assert!(body.get(*key).is_none(), "{key} must be dropped on the effort-only tier");
    }
}

const EXTRA_HIGH_THINKING: Thinking = Thinking {
    level: ThinkingLevel::Xhigh,
    budget_tokens: 2_048,
};

#[test]
fn reasoning_on_tiers_retry_extra_high_as_high_before_ending_in_an_empty_field_set() {
    let full_extra_high = reasoning_on_fields(EXTRA_HIGH_THINKING, 0);
    assert_eq!(full_extra_high.len(), REASONING_OFF_KEYS.len());
    assert_eq!(full_extra_high["reasoning_effort"], "xhigh");
    let full_high = reasoning_on_fields(EXTRA_HIGH_THINKING, 1);
    assert_eq!(full_high.len(), REASONING_OFF_KEYS.len());
    assert_eq!(full_high["reasoning_effort"], "high");
    assert_eq!(full_high["thinking"]["budget_tokens"], 2_048);
    assert_eq!(
        serde_json::Value::Object(reasoning_on_fields(EXTRA_HIGH_THINKING, 2)),
        json!({"reasoning_effort": "xhigh"})
    );
    assert_eq!(
        serde_json::Value::Object(reasoning_on_fields(EXTRA_HIGH_THINKING, 3)),
        json!({"reasoning_effort": "high"})
    );
    assert!(reasoning_on_fields(EXTRA_HIGH_THINKING, 4).is_empty());
}

#[test]
fn reasoning_on_tiers_repeat_themselves_for_levels_every_provider_knows() {
    assert_eq!(
        reasoning_on_fields(MEDIUM_THINKING, 0),
        reasoning_on_fields(MEDIUM_THINKING, 1)
    );
    assert_eq!(
        reasoning_on_fields(MEDIUM_THINKING, 2),
        reasoning_on_fields(MEDIUM_THINKING, 3)
    );
}

#[tokio::test]
async fn extra_high_rejected_by_value_retries_as_high_with_every_key_and_stays_there() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({"reasoning_effort": "xhigh"})))
        .respond_with(ResponseTemplate::new(400).set_body_string("invalid reasoning_effort"))
        .with_priority(1)
        .mount(&server)
        .await;
    mount_plain_answer(&server).await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    assert_eq!(stream_plain_round(&provider, EXTRA_HIGH_THINKING).await.unwrap(), "ok");
    assert_eq!(stream_plain_round(&provider, EXTRA_HIGH_THINKING).await.unwrap(), "ok");
    assert_eq!(stream_plain_round(&provider, MEDIUM_THINKING).await.unwrap(), "ok");

    let bodies = received_bodies(&server).await;
    assert_eq!(bodies.len(), 4);
    assert_eq!(bodies[0]["reasoning_effort"], "xhigh");
    for body in &bodies[1..3] {
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["thinking"]["budget_tokens"], 2_048);
    }
    assert_eq!(bodies[3]["reasoning_effort"], "medium");
    assert_eq!(bodies[3]["thinking"]["budget_tokens"], 2_048);
}

#[tokio::test]
async fn extra_high_on_a_strict_provider_walks_down_to_the_high_effort_alone() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({"thinking": {"type": "enabled"}})))
        .respond_with(ResponseTemplate::new(400).set_body_string("unrecognized request argument"))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({"reasoning_effort": "xhigh"})))
        .respond_with(ResponseTemplate::new(400).set_body_string("invalid reasoning_effort"))
        .with_priority(2)
        .mount(&server)
        .await;
    mount_plain_answer(&server).await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    assert_eq!(stream_plain_round(&provider, EXTRA_HIGH_THINKING).await.unwrap(), "ok");
    assert_eq!(stream_plain_round(&provider, MEDIUM_THINKING).await.unwrap(), "ok");

    let bodies = received_bodies(&server).await;
    assert_eq!(bodies.len(), 5);
    assert_eq!(bodies[0]["reasoning_effort"], "xhigh");
    assert_eq!(bodies[1]["reasoning_effort"], "high");
    assert!(bodies[1].get("thinking").is_some());
    assert_effort_only_body(&bodies[2], "xhigh");
    assert_effort_only_body(&bodies[3], "high");
    assert_effort_only_body(&bodies[4], "medium");
}

async fn mount_plain_answer(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}),
        ]))
        .mount(server)
        .await;
}

async fn stream_plain_round(provider: &Provider, thinking: Thinking) -> Result<String, ProviderError> {
    let cancel = AtomicBool::new(false);
    let output = provider
        .stream_round(
            RoundRequest {
                model: "chat",
                messages: json!([]),
                tools: None,
                max_tokens: 8_192,
                thinking: thinking,
                cancel: &cancel,
            },
            &mut ignore_delta,
        )
        .await?;
    Ok(output.text)
}

async fn received_bodies(server: &MockServer) -> Vec<serde_json::Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect()
}

#[tokio::test]
async fn cancellation_and_truncated_streams_are_handled_cleanly() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {"content": "first"}}]}),
            json!({"choices": [{"delta": {"content": "second"}}]}),
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string("data: {\"choices\":[{\"delta\":{\"content\":\"cut\"}}]}\n\n"),
        )
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let cancelled = provider
        .stream_round(
            RoundRequest {
                model: "chat",
                messages: json!([]),
                tools: None,
                max_tokens: 512,
                thinking: Thinking::OFF,
                cancel: &cancel,
            },
            &mut |_| {
                cancel.store(true, Ordering::SeqCst);
            },
        )
        .await
        .unwrap();
    assert!(cancelled.cancelled);

    let active_cancel = AtomicBool::new(false);
    let truncated_error = provider
        .stream_round(
            RoundRequest {
                model: "chat",
                messages: json!([]),
                tools: None,
                max_tokens: 512,
                thinking: Thinking::OFF,
                cancel: &active_cancel,
            },
            &mut ignore_delta,
        )
        .await
        .unwrap_err();
    assert_eq!(truncated_error, ProviderError::Response);
}

#[tokio::test]
async fn unclosed_tool_call_tags_string_arguments_and_native_precedence_behave_consistently() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": []}),
            json!({"choices": [{"delta": {"content": "Keep <tool_call>{\"name\":\"read_message\",\"arguments\":\"{\\\"ref\\\":3}\"}</tool_call><tool_call>{\"name\":\"cut"}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse_response(&[
            json!({"choices": [{"delta": {
                "content": "<tool_call>{\"name\":\"fallback\"}</tool_call>",
                "tool_calls": [{"index": 0, "id": "native_1", "function": {"name": "list_labels", "arguments": "{}"}}]
            }, "finish_reason": "tool_calls"}]}),
        ]))
        .mount(&server)
        .await;

    let provider = Provider::new(&format!("{}/v1", server.uri()), None).unwrap();
    let cancel = AtomicBool::new(false);
    let tools = sample_tools();
    let make_req = || RoundRequest {
        model: "qwen",
        messages: json!([]),
        tools: Some(&tools),
        max_tokens: 512,
        thinking: Thinking::OFF,
        cancel: &cancel,
    };
    let first = provider
        .stream_round(make_req(), &mut ignore_delta)
        .await
        .unwrap();
    assert_eq!(first.text, "Keep ");
    assert_eq!(
        first.tool_calls,
        vec![ToolCall {
            id: "call_text_1".into(),
            name: "read_message".into(),
            arguments: "{\"ref\":3}".into(),
        }]
    );

    let second = provider
        .stream_round(make_req(), &mut ignore_delta)
        .await
        .unwrap();
    assert!(second.text.is_empty());
    assert_eq!(second.tool_calls.len(), 1);
    assert_eq!(second.tool_calls[0].id, "native_1");
    assert_eq!(second.tool_calls[0].name, "list_labels");
}
