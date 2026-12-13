use latentmail_lib::ai::{AiEndpoint, EndpointTarget};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use latentmail_lib::{
    ai::{
        harness::{
            budget::HarnessLimits,
            references::MessageIdentity,
            session::{ConversationCommit, SessionBeginRequest},
            start_with,
            transcript::{
                ContextReading, ExchangeStart, PinnedCatalogue, ProviderMessagesInput,
                ToolCallRecord, ToolResultRecord, Transcript, TranscriptTurn,
            },
            HarnessConfig, StartRunInput,
        },
        tools::{
            current_context::CURRENT_CONTEXT_NAME, parse_json_args, tool_schema, CanonicalInput,
            Tool, ToolContext, ToolDisplay, ToolFailure, ToolFuture, ToolOutcome, ToolRegistry,
            LIST_TOOLS_NAME, SEMANTIC_SEARCH_NAME,
        },
        AiService, BaseUrlUpdate, ChatModelUpdate, EnabledUpdate, IndexState, ThinkingUpdate,
    },
    events::AI_CHAT_EVENT,
    storage::{
        Account, AccountAiConfigRepository, AccountRepository, EmbeddingModelSpec,
        EmbeddingRepository, HtmlPresence, Message, MessageEmbedding, MessageRepository, Storage,
        ThinkingLevel,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Listener, Manager, Runtime};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, Request, Respond, ResponseTemplate,
};

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EchoArgs {
    #[schemars(description = "Lookup key.")]
    #[serde(default)]
    query: String,
}

struct FakeSemanticTool;

impl<R: Runtime> Tool<R> for FakeSemanticTool {
    fn name(&self) -> &'static str {
        SEMANTIC_SEARCH_NAME
    }

    fn description(&self) -> &'static str {
        "Fake semantic search tool."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<EchoArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: EchoArgs = parse_json_args(SEMANTIC_SEARCH_NAME, raw_arguments, "{}")?;
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(&self, input: &CanonicalInput, _context: &ToolContext<R>) -> Option<String> {
        input.json.get("query").and_then(Value::as_str).map(str::to_owned)
    }

    fn execute<'a>(&'a self, context: &'a ToolContext<R>, input: &'a CanonicalInput) -> ToolFuture<'a> {
        let query = input
            .json
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let references = context.references.clone();
        Box::pin(async move {
            let assigned = references
                .assign(MessageIdentity {
                    message_id: "msg-1".into(),
                    thread_id: "thr-1".into(),
                    sender: "Anna <anna@example.com>".into(),
                    subject: "Electricity bill".into(),
                    sent_at: 1_700_000_000,
                })
                .unwrap();
            ToolOutcome::done(
                format!("[{}] Found bill for {query}", assigned.reference),
                ToolDisplay {
                    target: Some(query),
                    count: Some(1),
                    preview: vec!["[1] Electricity bill".into()],
                    more_count: 0,
                    references: crate::support::displayed_reference(assigned),
                    error: None,
                    catalogue: None,
                },
            )
        })
    }
}

struct UnavailableContextTool;

impl<R: Runtime> Tool<R> for UnavailableContextTool {
    fn name(&self) -> &'static str {
        CURRENT_CONTEXT_NAME
    }

    fn description(&self) -> &'static str {
        "Fake context tool that always fails."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<EchoArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: EchoArgs = parse_json_args(CURRENT_CONTEXT_NAME, raw_arguments, "{}")?;
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(&self, _input: &CanonicalInput, _context: &ToolContext<R>) -> Option<String> {
        None
    }

    fn execute<'a>(&'a self, _context: &'a ToolContext<R>, _input: &'a CanonicalInput) -> ToolFuture<'a> {
        Box::pin(async { ToolOutcome::failed(ToolFailure::public("Clock unavailable"), None) })
    }
}

struct SequenceResponder {
    counter: AtomicUsize,
    bodies: Vec<String>,
    captured: Arc<Mutex<Vec<Value>>>,
}

impl Respond for SequenceResponder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let parsed: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        self.captured.lock().unwrap().push(parsed);
        let index = self.counter.fetch_add(1, Ordering::SeqCst);
        let body = self
            .bodies
            .get(index)
            .cloned()
            .unwrap_or_else(|| sse_text_response("fallback"));
        ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string(body)
    }
}

fn sse_chunk(delta: Value, finish_reason: Option<&str>) -> String {
    let payload = json!({
        "choices": [{
            "delta": delta,
            "finish_reason": finish_reason,
        }]
    });
    format!("data: {payload}\n\n")
}

fn sse_text_response(text: &str) -> String {
    format!(
        "{}{}data: [DONE]\n\n",
        sse_chunk(json!({"content": text}), None),
        sse_chunk(json!({}), Some("stop"))
    )
}

struct ThinkingToolSpec<'a> {
    thinking: &'a str,
    interim: &'a str,
    tool: &'a str,
    args: &'a str,
}

fn sse_thinking_and_tool_call(spec: ThinkingToolSpec<'_>) -> String {
    format!(
        "{}{}{}{}data: [DONE]\n\n",
        sse_chunk(json!({"reasoning_content": spec.thinking}), None),
        sse_chunk(json!({"content": spec.interim}), None),
        sse_chunk(
            json!({"tool_calls": [{"index": 0, "id": "call_1", "function": {"name": spec.tool, "arguments": spec.args}}]}),
            None
        ),
        sse_chunk(json!({}), Some("tool_calls"))
    )
}

struct SessionFixture {
    _directory: tempfile::TempDir,
    storage: Storage,
    app: tauri::App<tauri::test::MockRuntime>,
    service: AiService,
    events: Arc<Mutex<Vec<Value>>>,
}

async fn build_fixture(base_url: &str) -> SessionFixture {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    AccountRepository::upsert(&storage.connection().unwrap(), &sample_account()).unwrap();
    let service = AiService::new(storage.clone());
    let app = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    app.manage(service.clone());
    configure_ready_account(&app, &service, base_url).await;
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let listener_events = Arc::clone(&events);
    app.listen(AI_CHAT_EVENT, move |event| {
        let parsed: Value = serde_json::from_str(event.payload()).unwrap();
        listener_events.lock().unwrap().push(parsed);
    });
    SessionFixture {
        _directory: directory,
        storage: storage,
        app: app,
        service: service,
        events: events,
    }
}

fn sample_account() -> Account {
    Account {
        id: "acc-1".into(),
        email: "me@example.com".into(),
        display_name: "Me".into(),
        avatar_url: None,
        history_id: None,
        needs_reauthentication: false,
        created_at: 1,
        updated_at: 1,
    }
}

async fn configure_ready_account(
    app: &tauri::App<tauri::test::MockRuntime>,
    service: &AiService,
    base_url: &str,
) {
    service
        .set_enabled(
            app.handle(),
            EnabledUpdate {
                account_id: "acc-1".into(),
                enabled: true,
            },
        )
        .await
        .unwrap();
    service
        .set_base_url(
            app.handle(),
            BaseUrlUpdate {
                target: EndpointTarget {
                    account_id: "acc-1".into(),
                    endpoint: AiEndpoint::Shared,
                },
                base_url: base_url.to_owned(),
            },
        )
        .await
        .unwrap();
    service
        .set_chat_model(
            app.handle(),
            ChatModelUpdate {
                account_id: "acc-1".into(),
                model: Some("local-chat".into()),
            },
        )
        .await
        .unwrap();
}

fn seed_usable_semantic_index(storage: &Storage) {
    let connection = storage.connection().unwrap();
    AccountAiConfigRepository::set_embedding_model(
        &connection,
        "acc-1",
        EmbeddingModelSpec {
            model: "embed",
            dimensions: 2,
        },
    )
    .unwrap();
    EmbeddingRepository::create(&connection, "acc-1", 2).unwrap();
    MessageRepository::write_full_state(
        &connection,
        &Message {
            account_id: "acc-1".into(),
            id: "msg-1".into(),
            thread_id: "thr-1".into(),
            rfc_message_id: None,
            sender: "Anna <anna@example.com>".into(),
            recipients: "me@example.com".into(),
            subject: "Bill".into(),
            sent_at: 1_700_000_000,
            snippet: "Bill".into(),
            html_body: None,
            plain_body: Some("Bill".into()),
            has_attachments: false,
            is_unread: false,
            is_starred: false,
            history_id: 1,
            truncated_body: Some("Bill".into()),
            html_presence: HtmlPresence::Absent,
        },
    )
    .unwrap();
    let seq: i64 = connection
        .query_row(
            "SELECT seq FROM messages WHERE account_id='acc-1' AND id='msg-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    EmbeddingRepository::write(
        &connection,
        "acc-1",
        &[MessageEmbedding {
            message_seq: seq,
            chunk_index: 0,
            vector: vec![1.0, 0.0],
        }],
    )
    .unwrap();
}

async fn wait_for_done_count(events: &Arc<Mutex<Vec<Value>>>, expected_done: usize) -> Vec<Value> {
    tokio::time::timeout(Duration::from_secs(2), poll_done_events(events, expected_done))
        .await
        .unwrap()
}

async fn poll_done_events(events: &Arc<Mutex<Vec<Value>>>, expected_done: usize) -> Vec<Value> {
    loop {
        let snapshot = events.lock().unwrap().clone();
        let done_count = snapshot
            .iter()
            .filter(|event| event["kind"] == "done")
            .count();
        if done_count >= expected_done {
            return snapshot;
        }
        tokio::task::yield_now().await;
    }
}

fn seed_session_state(service: &AiService) -> String {
    let registry = service.session();
    let first = registry
        .begin(SessionBeginRequest {
            account_id: "acc-1",
            session_id: "sess-1",
            question: "Q1",
            open_thread_id: None,
        })
        .unwrap();
    first
        .conversation
        .references
        .assign(MessageIdentity {
            message_id: "msg-1".into(),
            thread_id: "thr-1".into(),
            sender: "a@example.com".into(),
            subject: "Subj".into(),
            sent_at: 100,
        })
        .unwrap();
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only("Q1"));
    transcript.push_turn(TranscriptTurn::AssistantText {
        text: "A1 [1]".into(),
    });
    assert!(registry
        .commit_conversation(ConversationCommit {
            request_id: first.request_id.clone(),
            transcript: transcript,
            pinned_catalogue: Some(PinnedCatalogue {
                fingerprint: "fp-1".into(),
                call_id: "call-0".into(),
                result_text: "tools".into(),
                model_tool_names: vec![],
            }),
            summary: Some("earlier".into()),
            system_prompt: "SYSTEM".into(),
        })
        .unwrap());
    assert!(registry.retire(&first.request_id).unwrap());
    first.request_id
}

#[test]
fn session_registry_resets_conversation_on_new_session_account_switch_and_removal() {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    let service = AiService::new(storage);
    let seeded_request = seed_session_state(&service);
    let registry = service.session();

    let snapshot = registry.snapshot().unwrap();
    assert_eq!(snapshot.reference_count, 1);
    assert_eq!(snapshot.transcript.exchange_count(), 1);
    assert!(snapshot.pinned_catalogue.is_some());
    assert_eq!(snapshot.summary.as_deref(), Some("earlier"));
    assert_eq!(snapshot.system_prompt.as_deref(), Some("SYSTEM"));

    let new_chat = registry
        .begin(SessionBeginRequest {
            account_id: "acc-1",
            session_id: "sess-2",
            question: "Fresh",
            open_thread_id: None,
        })
        .unwrap();
    assert!(new_chat.conversation.transcript.exchanges().is_empty());
    assert!(new_chat.conversation.pinned_catalogue.is_none());
    assert!(new_chat.conversation.summary.is_none());
    assert!(new_chat.conversation.system_prompt.is_none());
    assert!(new_chat.conversation.references.is_empty().unwrap());
    assert!(!registry
        .commit_conversation(ConversationCommit {
            request_id: seeded_request,
            transcript: Transcript::new(),
            pinned_catalogue: None,
            summary: None,
            system_prompt: "SYSTEM".into(),
        })
        .unwrap());

    service.begin_removal("acc-other").unwrap();
    assert!(!new_chat.cancel.load(Ordering::SeqCst));
    service.begin_removal("acc-1").unwrap();
    assert!(new_chat.cancel.load(Ordering::SeqCst));
    let cleared = registry.snapshot().unwrap();
    assert!(cleared.session_id.is_empty());
    assert!(cleared.account_id.is_empty());
    assert!(!cleared.has_active);
    assert_eq!(cleared.reference_count, 0);
    assert!(cleared.system_prompt.is_none());
}

fn begin_in_first_session(service: &AiService, question: &str) -> String {
    service
        .session()
        .begin(SessionBeginRequest {
            account_id: "acc-1",
            session_id: "sess-1",
            question: question,
            open_thread_id: None,
        })
        .unwrap()
        .request_id
}

fn single_answer_transcript(question: &str, answer: &str) -> Transcript {
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only(question));
    transcript.push_turn(TranscriptTurn::AssistantText {
        text: answer.into(),
    });
    transcript
}

fn commit_transcript(service: &AiService, request_id: &str, transcript: Transcript) -> bool {
    service
        .session()
        .commit_conversation(ConversationCommit {
            request_id: request_id.to_owned(),
            transcript: transcript,
            pinned_catalogue: None,
            summary: None,
            system_prompt: "SYSTEM".into(),
        })
        .unwrap()
}

#[test]
fn a_cancelled_request_commits_until_a_newer_request_begins_and_never_after() {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    let service = AiService::new(storage);
    let registry = service.session();

    let cancelled_before_successor = begin_in_first_session(&service, "First");
    assert!(registry.cancel(&cancelled_before_successor).unwrap());
    let partial_first = single_answer_transcript("First", "Partial first");
    assert!(commit_transcript(
        &service,
        &cancelled_before_successor,
        partial_first.clone()
    ));
    assert_eq!(registry.snapshot().unwrap().transcript, partial_first);

    let cancelled_request = begin_in_first_session(&service, "Second");
    assert!(registry.cancel(&cancelled_request).unwrap());
    let successor_request = begin_in_first_session(&service, "Third");
    let successor_transcript = single_answer_transcript("Third", "Successor answer");
    assert!(commit_transcript(
        &service,
        &successor_request,
        successor_transcript.clone()
    ));
    assert!(registry.retire(&successor_request).unwrap());

    let stale_transcript = single_answer_transcript("Second", "Stale partial");
    assert!(!commit_transcript(
        &service,
        &cancelled_request,
        stale_transcript
    ));
    assert!(!commit_transcript(
        &service,
        &cancelled_before_successor,
        Transcript::new()
    ));
    let snapshot = registry.snapshot().unwrap();
    assert_eq!(snapshot.transcript, successor_transcript);
    assert!(!snapshot.has_active);
}

fn sample_two_exchange_transcript() -> Transcript {
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only("First question"));
    transcript.push_turn(TranscriptTurn::ToolRound {
        interim_text: Some("Checking bills".into()),
        calls: vec![ToolCallRecord {
            call_id: "c1".into(),
            tool: "search_messages".into(),
            raw_arguments: "{\"query\":\"bill\"}".into(),
            canonical_key: Some("{\"query\":\"bill\"}".into()),
            input_json: json!({"query": "bill"}),
        }],
        results: vec![ToolResultRecord {
            call_id: "c1".into(),
            tool: "search_messages".into(),
            canonical_key: Some("{\"query\":\"bill\"}".into()),
            content: "[1] November bill".into(),
            shown_references: vec![1],
            intact: true,
        }],
    });
    transcript.push_turn(TranscriptTurn::AssistantText {
        text: "Answer 1 [1]".into(),
    });
    transcript.push_exchange(crate::support::question_only("Second question"));
    transcript
}

#[test]
fn a_context_reading_follows_the_question_and_the_pinned_catalogue() {
    let mut transcript = Transcript::new();
    transcript.push_exchange(ExchangeStart {
        question: "What came in today?".into(),
        context_reading: Some(ContextReading {
            call_id: "ctx-1".into(),
            content: "Current date and time: today".into(),
        }),
    });
    let pinned = PinnedCatalogue {
        fingerprint: "fp".into(),
        call_id: "call_list_0".into(),
        result_text: "TOOL REF".into(),
        model_tool_names: vec!["search_messages".into()],
    };
    let rendered = transcript.to_provider_messages(ProviderMessagesInput {
        base_system_prompt: "SYSTEM",
        summary: None,
        pinned: Some(&pinned),
    });
    let messages = rendered.as_array().unwrap();
    assert_eq!(messages.len(), 6);
    assert_eq!(messages[3]["content"], "TOOL REF");
    assert_eq!(
        messages[4],
        json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [{
                "id": "ctx-1",
                "type": "function",
                "function": {"name": CURRENT_CONTEXT_NAME, "arguments": "{}"},
            }],
        })
    );
    assert_eq!(
        messages[5],
        json!({"role": "tool", "tool_call_id": "ctx-1", "content": "Current date and time: today"})
    );
    assert_eq!(transcript.message_count(), 3);

    transcript.push_exchange(crate::support::question_only("And yesterday?"));
    let labelled = transcript.render_earlier_exchanges_labelled(None, 1).unwrap();
    assert!(labelled.contains("USER:\nWhat came in today?\n\nTOOL RESULT (current_context):\nCurrent date and time: today"));
}

#[test]
fn transcript_anchors_pinned_list_tools_after_first_retained_user_and_stubs_oldest_first() {
    let mut transcript = sample_two_exchange_transcript();
    assert!(!transcript.has_intact_call_in_current_exchange("search_messages", "{\"query\":\"bill\"}"));

    let pinned = PinnedCatalogue {
        fingerprint: "fp".into(),
        call_id: "call_list_0".into(),
        result_text: "TOOL REF".into(),
        model_tool_names: vec!["search_messages".into()],
    };
    let initial_messages = transcript.to_provider_messages(ProviderMessagesInput {
        base_system_prompt: "SYSTEM",
        summary: None,
        pinned: Some(&pinned),
    });
    let array = initial_messages.as_array().unwrap();
    assert_eq!(array[0]["role"], "system");
    assert_eq!(array[1]["content"], "First question");
    assert_eq!(array[2]["tool_calls"][0]["function"]["name"], LIST_TOOLS_NAME);
    assert_eq!(array[3]["content"], "TOOL REF");
    assert_eq!(array[4]["content"], "Checking bills");

    let labelled = transcript
        .render_earlier_exchanges_labelled(Some("PREV"), 1)
        .unwrap();
    assert!(labelled.contains("EARLIER SUMMARY:\nPREV"));
    assert!(labelled.contains("USER:\nFirst question"));
    assert!(labelled.contains("ASSISTANT:\nChecking bills"));
    assert!(labelled.contains("TOOL CALL: search_messages"));
    assert!(labelled.contains("TOOL RESULT (search_messages):\n[1] November bill"));

    assert!(
        transcript
            .render_earlier_exchanges_labelled(Some("PREV"), 0)
            .is_none()
    );
    assert!(
        transcript
            .render_current_older_rounds_labelled(Some("PREV"), 1)
            .is_none()
    );
    assert!(!Transcript::new().stub_oldest_intact_result());

    assert!(transcript.stub_oldest_intact_result());
    assert!(!transcript.stub_oldest_intact_result());

    transcript.drop_earlier_exchanges(1);
    let after_drop = transcript.to_provider_messages(ProviderMessagesInput {
        base_system_prompt: "SYSTEM",
        summary: Some("QUESTIONS AND ANSWERS\n- Q1"),
        pinned: Some(&pinned),
    });
    let after_array = after_drop.as_array().unwrap();
    assert!(after_array[0]["content"]
        .as_str()
        .unwrap()
        .contains("# Summary of the earlier conversation"));
    assert_eq!(after_array[1]["content"], "Second question");
    assert_eq!(after_array[2]["tool_calls"][0]["function"]["name"], LIST_TOOLS_NAME);
    assert_eq!(after_array[3]["role"], "tool");
}

const MODEL_TOOLS_WITHOUT_SEMANTIC: [&str; 9] = [
    "current_context",
    "current_view",
    "list_labels",
    "lookup_contacts",
    "mailbox_overview",
    "read_attachment",
    "read_message",
    "read_thread",
    "search_messages",
];

fn catalogue_results(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|event| event["kind"] == "toolCallFinished" && event["round"] == 0)
        .collect()
}

#[tokio::test]
async fn list_tools_runs_on_first_question_skips_when_unchanged_and_reruns_on_fingerprint_change() {
    let server = MockServer::start().await;
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(SequenceResponder {
            counter: AtomicUsize::new(0),
            bodies: vec![
                sse_text_response("Answer 1"),
                sse_text_response("Answer 2"),
                sse_text_response("Answer 3"),
                sse_text_response("Answer 4"),
            ],
            captured: Arc::clone(&captured),
        })
        .mount(&server)
        .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeSemanticTool));

    run_question(&fixture, &registry, "Q1").await;
    let after_q1 = wait_for_done_count(&fixture.events, 1).await;
    let q1_list = catalogue_results(&after_q1);
    assert_eq!(q1_list.len(), 1);
    assert_eq!(q1_list[0]["catalogue"]["firstRun"], true);
    assert_eq!(q1_list[0]["count"], MODEL_TOOLS_WITHOUT_SEMANTIC.len());
    assert_eq!(q1_list[0]["catalogue"]["toolNames"], json!(MODEL_TOOLS_WITHOUT_SEMANTIC));

    run_question(&fixture, &registry, "Q2").await;
    let after_q2 = wait_for_done_count(&fixture.events, 2).await;
    let q2_list = catalogue_results(&after_q2);
    assert_eq!(q2_list.len(), 1);

    seed_usable_semantic_index(&fixture.storage);
    run_question(&fixture, &registry, "Q3").await;
    let after_q3 = wait_for_done_count(&fixture.events, 3).await;
    let q3_list = catalogue_results(&after_q3);
    assert_eq!(q3_list.len(), 2);
    assert_eq!(q3_list[1]["catalogue"]["firstRun"], false);
    assert_eq!(q3_list[1]["catalogue"]["added"], json!([SEMANTIC_SEARCH_NAME]));
    assert_eq!(q3_list[1]["catalogue"]["removed"], json!([]));

    fixture
        .service
        .set_index_state("acc-1", IndexState::Building)
        .unwrap();
    run_question(&fixture, &registry, "Q4").await;
    let after_q4 = wait_for_done_count(&fixture.events, 4).await;
    let q4_list = catalogue_results(&after_q4);
    assert_eq!(q4_list.len(), 3);
    assert_eq!(q4_list[2]["catalogue"]["added"], json!([]));
    assert_eq!(q4_list[2]["catalogue"]["removed"], json!([SEMANTIC_SEARCH_NAME]));
}

#[tokio::test]
async fn follow_up_carries_interim_text_and_tool_results_never_thinking_and_refuses_manual_list_tools() {
    let server = MockServer::start().await;
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(SequenceResponder {
            counter: AtomicUsize::new(0),
            bodies: vec![
                sse_thinking_and_tool_call(ThinkingToolSpec {
                    thinking: "SECRET_THINKING_Q1",
                    interim: "Interim note Q1",
                    tool: SEMANTIC_SEARCH_NAME,
                    args: "{\"query\":\"bill\"}",
                }),
                sse_text_response("Final answer Q1 [1]"),
                sse_thinking_and_tool_call(ThinkingToolSpec {
                    thinking: "SECRET_THINKING_Q2",
                    interim: "",
                    tool: LIST_TOOLS_NAME,
                    args: "{}",
                }),
                sse_text_response("Follow-up answer [1]"),
            ],
            captured: Arc::clone(&captured),
        })
        .mount(&server)
        .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    seed_usable_semantic_index(&fixture.storage);
    fixture
        .service
        .set_thinking(
            fixture.app.handle(),
            ThinkingUpdate {
                account_id: "acc-1".into(),
                level: ThinkingLevel::Medium,
            },
        )
        .await
        .unwrap();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeSemanticTool));

    run_question(&fixture, &registry, "First question").await;
    wait_for_done_count(&fixture.events, 1).await;

    run_question(&fixture, &registry, "Second question").await;
    let all_events = wait_for_done_count(&fixture.events, 2).await;

    let sent_requests = captured.lock().unwrap().clone();
    assert_eq!(sent_requests.len(), 4);
    let q2_round1_body = sent_requests[2].to_string();
    assert!(q2_round1_body.contains("Interim note Q1"));
    assert!(q2_round1_body.contains("[1] Found bill for bill"));
    assert!(q2_round1_body.contains("Final answer Q1 [1]"));
    assert!(!q2_round1_body.contains("SECRET_THINKING_Q1"));
    let q2_round2_body = sent_requests[3].to_string();
    assert!(!q2_round2_body.contains("SECRET_THINKING_Q2"));
    assert!(q2_round2_body.contains(
        "You already called list_tools with this input. Its result is earlier in the conversation."
    ));
    assert!(all_events.iter().any(|event| {
        event["kind"] == "toolCallFinished" && event["round"] == 1 && event["outcome"] == "failed"
    }));
}

struct Question<'a> {
    text: &'a str,
    open_thread_id: Option<&'a str>,
}

async fn run_question(
    fixture: &SessionFixture,
    registry: &ToolRegistry<tauri::test::MockRuntime>,
    question: &str,
) {
    let closed_email_question = Question {
        text: question,
        open_thread_id: None,
    };
    ask(fixture, registry, closed_email_question).await;
}

async fn ask(
    fixture: &SessionFixture,
    registry: &ToolRegistry<tauri::test::MockRuntime>,
    question: Question<'_>,
) {
    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            thinking_override: None,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: question.text,
                open_thread_id: question.open_thread_id,
            },
        },
        HarnessConfig {
            registry: registry.clone(),
            limits: HarnessLimits::default(),
        },
    )
    .await
    .unwrap();
}

async fn two_answered_questions(open_thread_on_follow_up: Option<&str>) -> Vec<Value> {
    let server = MockServer::start().await;
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(SequenceResponder {
            counter: AtomicUsize::new(0),
            bodies: vec![sse_text_response("Answer 1"), sse_text_response("Answer 2")],
            captured: Arc::clone(&captured),
        })
        .mount(&server)
        .await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    run_question(&fixture, &registry, "Q1").await;
    wait_for_done_count(&fixture.events, 1).await;
    let follow_up = Question {
        text: "Q2",
        open_thread_id: open_thread_on_follow_up,
    };
    ask(&fixture, &registry, follow_up).await;
    wait_for_done_count(&fixture.events, 2).await;
    captured.lock().unwrap().clone()
}

fn request_messages(request: &Value) -> &[Value] {
    request["messages"].as_array().unwrap()
}

fn context_call_name(message: &Value) -> &str {
    message["tool_calls"][0]["function"]["name"].as_str().unwrap()
}

#[tokio::test]
async fn a_follow_up_question_extends_the_previous_request_byte_for_byte() {
    let requests = two_answered_questions(Some("thread-open")).await;
    assert_eq!(requests.len(), 2);
    let first = request_messages(&requests[0]);
    let follow_up = request_messages(&requests[1]);

    assert_eq!(first.len(), 6);
    assert_eq!(follow_up[..first.len()], *first);
    assert_eq!(requests[1]["tools"], requests[0]["tools"]);
    assert!(!first[0]["content"].as_str().unwrap().contains("Current date and time"));

    assert_eq!(first[1]["content"], "Q1");
    assert_eq!(context_call_name(&first[2]), LIST_TOOLS_NAME);
    assert_eq!(context_call_name(&first[4]), CURRENT_CONTEXT_NAME);
    let first_reading = first[5]["content"].as_str().unwrap();
    assert!(first_reading.starts_with("Current date and time: "));
    assert!(first_reading.ends_with("The user has no email open right now."));

    assert_eq!(follow_up[6], json!({"role": "assistant", "content": "Answer 1"}));
    assert_eq!(follow_up[7]["content"], "Q2");
    assert_eq!(context_call_name(&follow_up[8]), CURRENT_CONTEXT_NAME);
    assert_eq!(follow_up[9]["tool_call_id"], follow_up[8]["tool_calls"][0]["id"]);
    assert_ne!(follow_up[9]["tool_call_id"], first[5]["tool_call_id"]);
    assert!(follow_up[9]["content"]
        .as_str()
        .unwrap()
        .contains("The user has an email open right now."));
}

#[tokio::test]
async fn a_follow_up_question_reuses_the_system_prompt_committed_by_the_chat() {
    let server = MockServer::start().await;
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(SequenceResponder {
            counter: AtomicUsize::new(0),
            bodies: vec![sse_text_response("Answer 1"), sse_text_response("Answer 2")],
            captured: Arc::clone(&captured),
        })
        .mount(&server)
        .await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    run_question(&fixture, &registry, "Q1").await;
    let after_q1 = wait_for_done_count(&fixture.events, 1).await;

    let snapshot = fixture.service.session().snapshot().unwrap();
    let first_system = captured.lock().unwrap()[0]["messages"][0]["content"].clone();
    assert_eq!(snapshot.system_prompt.as_deref(), first_system.as_str());

    let frozen = "FROZEN SYSTEM PROMPT";
    let latest_request_id = after_q1.last().unwrap()["requestId"].as_str().unwrap().to_owned();
    assert!(fixture
        .service
        .session()
        .commit_conversation(ConversationCommit {
            request_id: latest_request_id,
            transcript: snapshot.transcript,
            pinned_catalogue: snapshot.pinned_catalogue,
            summary: snapshot.summary,
            system_prompt: frozen.to_owned(),
        })
        .unwrap());

    run_question(&fixture, &registry, "Q2").await;
    wait_for_done_count(&fixture.events, 2).await;
    let follow_up = captured.lock().unwrap()[1].clone();
    assert_eq!(follow_up["messages"][0]["content"], frozen);
}

#[tokio::test]
async fn a_failed_context_reading_is_left_out_of_the_request() {
    let server = MockServer::start().await;
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(SequenceResponder {
            counter: AtomicUsize::new(0),
            bodies: vec![sse_text_response("Answer 1")],
            captured: Arc::clone(&captured),
        })
        .mount(&server)
        .await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(UnavailableContextTool));
    run_question(&fixture, &registry, "Q1").await;
    wait_for_done_count(&fixture.events, 1).await;

    let request = captured.lock().unwrap()[0].clone();
    let messages = request_messages(&request);
    assert_eq!(messages.len(), 4);
    assert_eq!(context_call_name(&messages[2]), LIST_TOOLS_NAME);
    let snapshot = fixture.service.session().snapshot().unwrap();
    assert!(snapshot.transcript.exchanges()[0].context_reading.is_none());
}
