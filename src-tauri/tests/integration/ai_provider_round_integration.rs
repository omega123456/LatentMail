use std::sync::atomic::{AtomicBool, Ordering};

use latentmail_lib::ai::provider::{
    Provider, ProviderError, RoundDelta, RoundRequest, ThinkingMode, ToolCall, ToolDefinition,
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
                thinking: ThinkingMode::Off,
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
                thinking: ThinkingMode::On,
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
                thinking: ThinkingMode::Off,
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
async fn thinking_mode_on_omits_reasoning_off_fields_and_routes_both_structured_and_tagged_reasoning(
) {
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
                thinking: ThinkingMode::On,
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
    for key in REASONING_OFF_KEYS {
        assert!(body.get(key).is_none(), "{key} must not be sent when Thinking is on");
    }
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
                thinking: ThinkingMode::Off,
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
                thinking: ThinkingMode::Off,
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
                    thinking: ThinkingMode::Off,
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
    thinking: ThinkingMode,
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
async fn tools_unsupported_400_walks_ladder_only_when_thinking_off_and_requires_tools_in_request() {
    let tools = sample_tools();
    assert_400_classification(BadRequestCase {
        response_body: "This model does not support tool calling",
        tools: Some(&tools),
        thinking: ThinkingMode::On,
        expected_error: ProviderError::ToolsUnsupported,
        expected_attempts: 1,
    })
    .await;
    assert_400_classification(BadRequestCase {
        response_body: "function_call is not supported",
        tools: Some(&tools),
        thinking: ThinkingMode::Off,
        expected_error: ProviderError::ToolsUnsupported,
        expected_attempts: 4,
    })
    .await;
    assert_400_classification(BadRequestCase {
        response_body: "tool parameter rejected",
        tools: None,
        thinking: ThinkingMode::On,
        expected_error: ProviderError::Response,
        expected_attempts: 1,
    })
    .await;
}

#[tokio::test]
async fn thinking_on_rounds_do_not_read_or_advance_the_reasoning_ladder_tier() {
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
    let cancel = AtomicBool::new(false);
    assert!(provider
        .stream_round(
            RoundRequest {
                model: "chat",
                messages: json!([]),
                tools: None,
                max_tokens: 512,
                thinking: ThinkingMode::On,
                cancel: &cancel,
            },
            &mut |_| {},
        )
        .await
        .is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    let off_output = provider
        .stream_round(
            RoundRequest {
                model: "chat",
                messages: json!([]),
                tools: None,
                max_tokens: 512,
                thinking: ThinkingMode::Off,
                cancel: &cancel,
            },
            &mut |_| {},
        )
        .await
        .unwrap();
    assert_eq!(off_output.text, "ok");
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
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
                thinking: ThinkingMode::Off,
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
                thinking: ThinkingMode::Off,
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
        thinking: ThinkingMode::Off,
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
