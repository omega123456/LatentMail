use latentmail_lib::ai::{AiEndpoint, EndpointTarget};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use latentmail_lib::{
    ai::{
        harness::{
            budget::{ContextBudgets, HarnessLimits},
            compaction::{
                compact_to_fit, strip_unknown_references, validate_summary, CompactionContext,
                CompactionOutcome, CompactionState, SummaryBudget,
            },
            events::{ChatEventEmitter, EventIdentity},
            references::{MessageIdentity, ReferenceStore},
            session::{ConversationCommit, SessionBeginRequest},
            start_with,
            transcript::{
                PinnedCatalogue, ToolCallRecord, ToolResultRecord, Transcript, TranscriptTurn,
            },
            HarnessConfig, StartRunInput, ROUND_LIMIT_PROMPT,
        },
        provider::{Provider, Thinking},
        tools::{
            parse_json_args, tool_schema, CanonicalInput, Tool, ToolContext, ToolDisplay,
            ToolFuture, ToolOutcome, ToolRegistry,
        },
        AiService, BaseUrlUpdate, ChatModelUpdate, EnabledUpdate, ThinkingUpdate,
        TokenCountUpdate,
    },
    events::AI_CHAT_EVENT,
    storage::{
        Account, AccountRepository, Message, MessageRepository, Storage, ThinkingLevel,
        ThreadRepository, MIN_CONTEXT_WINDOW_TOKENS,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Listener, Manager, Runtime};
use tokio::sync::Notify;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, Request, Respond, ResponseTemplate,
};

const SUMMARISABLE_HISTORY_CHARS: usize = 45_000;
const FORCED_ANSWER_WINDOW_TOKENS: usize = 4_000;
const ORDINARY_OVERFLOW_WINDOW_TOKENS: usize = 6_000;
const NEWEST_ROUND_FITTING_CHARS: usize = 15_000;
const NEWEST_ROUND_OVERSIZED_CHARS: usize = 19_000;
const SUMMARY_PREFLIGHT_WINDOW_TOKENS: usize = 6_000;
const BULK_ROUNDS_UNTIL_COMPACTION: usize = 8;

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BulkArgs {
    #[schemars(description = "Chunk tag.")]
    tag: String,
    #[schemars(description = "Result size in characters.")]
    #[serde(default)]
    size: usize,
}

struct FakeBulkTool;

impl<R: Runtime> Tool<R> for FakeBulkTool {
    fn name(&self) -> &'static str {
        "bulk_fake"
    }

    fn description(&self) -> &'static str {
        "Returns large tool payloads for compaction tests."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<BulkArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let parsed: BulkArgs = parse_json_args("bulk_fake", raw_arguments, "{\"tag\":\"a\"}")?;
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(&self, input: &CanonicalInput, _context: &ToolContext<R>) -> Option<String> {
        input.json.get("tag").and_then(Value::as_str).map(str::to_owned)
    }

    fn execute<'a>(&'a self, context: &'a ToolContext<R>, input: &'a CanonicalInput) -> ToolFuture<'a> {
        let tag = input.json["tag"].as_str().unwrap_or("x").to_owned();
        let size = input.json["size"].as_u64().unwrap_or(4_000) as usize;
        let references = context.references.clone();
        Box::pin(async move {
            let assigned = references
                .assign(MessageIdentity {
                    message_id: format!("msg-{tag}"),
                    thread_id: format!("thr-{tag}"),
                    sender: "Billing <billing@example.com>".into(),
                    subject: format!("Invoice {tag}"),
                    sent_at: 1_700_000_000,
                })
                .unwrap();
            let filler = "a".repeat(size);
            ToolOutcome::done(
                format!("[{}] {tag} {filler}", assigned.reference),
                ToolDisplay {
                    target: Some(tag),
                    count: Some(1),
                    preview: vec![format!("[{}] Invoice", assigned.reference)],
                    more_count: 0,
                    references: crate::support::displayed_reference(assigned),
                    error: None,
                    catalogue: None,
                },
            )
        })
    }
}

struct ScriptedResponder {
    counter: AtomicUsize,
    responses: Vec<ResponseTemplate>,
    captured: Arc<Mutex<Vec<Value>>>,
}

impl Respond for ScriptedResponder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let parsed: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        self.captured.lock().unwrap().push(parsed);
        let index = self.counter.fetch_add(1, Ordering::SeqCst);
        self.responses
            .get(index)
            .cloned()
            .unwrap_or_else(|| sse_response(&sse_text("fallback")))
    }
}

fn sse_chunk(delta: Value, finish_reason: Option<&str>) -> String {
    let payload = json!({"choices": [{"delta": delta, "finish_reason": finish_reason}]});
    format!("data: {payload}\n\n")
}

pub(super) fn sse_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body.to_owned())
}

pub(super) fn sse_text(text: &str) -> String {
    format!(
        "{}{}data: [DONE]\n\n",
        sse_chunk(json!({"content": text}), None),
        sse_chunk(json!({}), Some("stop"))
    )
}

pub(super) fn sse_tool_call(call_id: &str, name: &str, args: &str) -> String {
    format!(
        "{}{}data: [DONE]\n\n",
        sse_chunk(
            json!({"tool_calls": [{"index": 0, "id": call_id, "function": {"name": name, "arguments": args}}]}),
            None
        ),
        sse_chunk(json!({}), Some("tool_calls"))
    )
}

pub(super) fn json_completion_response(content: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "choices": [{
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop",
        }]
    }))
}

pub(super) fn valid_summary(body: &str) -> String {
    format!(
        "QUESTIONS AND ANSWERS\n- {body}\n\nFACTS FOUND\n- Bill total 112.40 GBP [1] and bogus [99].\n\nSEARCHES WITH NO RESULTS\n- none\n\nUNFINISHED\n- none"
    )
}

struct CompactionFixture {
    _directory: tempfile::TempDir,
    app: tauri::App<tauri::test::MockRuntime>,
    service: AiService,
    events: Arc<Mutex<Vec<Value>>>,
}

async fn build_fixture(base_url: &str) -> CompactionFixture {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    AccountRepository::upsert(&storage.connection().unwrap(), &sample_account()).unwrap();
    let service = AiService::new(storage);
    let app = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    app.manage(service.clone());
    configure_16k_account(&app, &service, base_url).await;
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = Arc::clone(&events);
    app.listen(AI_CHAT_EVENT, move |event| {
        let parsed: Value = serde_json::from_str(event.payload()).unwrap();
        sink.lock().unwrap().push(parsed);
    });
    CompactionFixture {
        _directory: directory,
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

pub(super) async fn configure_16k_account(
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
                model: Some("local-16k".into()),
            },
        )
        .await
        .unwrap();
    service
        .set_context_window(
            app.handle(),
            TokenCountUpdate {
                account_id: "acc-1".into(),
                tokens: MIN_CONTEXT_WINDOW_TOKENS,
            },
        )
        .await
        .unwrap();
}

pub(super) async fn mount_script(server: &MockServer, responses: Vec<ResponseTemplate>) -> Arc<Mutex<Vec<Value>>> {
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ScriptedResponder {
            counter: AtomicUsize::new(0),
            responses: responses,
            captured: Arc::clone(&captured),
        })
        .mount(server)
        .await;
    captured
}

pub(super) async fn wait_for_done(events: &Arc<Mutex<Vec<Value>>>, count: usize) -> Vec<Value> {
    tokio::time::timeout(Duration::from_secs(2), poll_done(events, count))
        .await
        .unwrap()
}

async fn poll_done(events: &Arc<Mutex<Vec<Value>>>, count: usize) -> Vec<Value> {
    loop {
        let snapshot = events.lock().unwrap().clone();
        if snapshot.iter().filter(|item| item["kind"] == "done").count() >= count {
            return snapshot;
        }
        tokio::task::yield_now().await;
    }
}

async fn wait_for_event_kind(events: &Arc<Mutex<Vec<Value>>>, kind: &str) {
    tokio::time::timeout(Duration::from_secs(1), poll_event_kind(events, kind))
        .await
        .unwrap();
}

async fn poll_event_kind(events: &Arc<Mutex<Vec<Value>>>, kind: &str) {
    loop {
        let matched = events
            .lock()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == kind);
        if matched {
            return;
        }
        tokio::task::yield_now().await;
    }
}

async fn start_bulk_question(
    fixture: &CompactionFixture,
    registry: &ToolRegistry<tauri::test::MockRuntime>,
    question: &str,
) -> String {
    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            thinking_override: None,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: question,
                open_thread_id: None,
            },
        },
        HarnessConfig {
            registry: registry.clone(),
            limits: HarnessLimits::default(),
        },
    )
    .await
    .unwrap()
}

fn seed_large_earlier_conversation(service: &AiService, chunk_chars: usize) -> String {
    let run = service
        .session()
        .begin(SessionBeginRequest {
            account_id: "acc-1",
            session_id: "sess-1",
            question: "Seed",
            open_thread_id: None,
        })
        .unwrap();
    run.conversation
        .references
        .assign(MessageIdentity {
            message_id: "msg-1".into(),
            thread_id: "thr-1".into(),
            sender: "Northgrid <billing@northgrid.co.uk>".into(),
            subject: "November bill".into(),
            sent_at: 1_700_000_000,
        })
        .unwrap();
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only("How much was my November bill?"));
    transcript.push_turn(TranscriptTurn::ToolRound {
        interim_text: None,
        calls: vec![ToolCallRecord {
            call_id: "seed-1".into(),
            tool: "bulk_fake".into(),
            raw_arguments: "{\"tag\":\"nov\"}".into(),
            canonical_key: Some("{\"size\":0,\"tag\":\"nov\"}".into()),
            input_json: json!({"tag": "nov", "size": 0}),
        }],
        results: vec![ToolResultRecord {
            call_id: "seed-1".into(),
            tool: "bulk_fake".into(),
            canonical_key: Some("{\"size\":0,\"tag\":\"nov\"}".into()),
            content: format!("[1] {}", "z".repeat(chunk_chars)),
            shown_references: vec![1],
            intact: true,
        }],
    });
    transcript.push_turn(TranscriptTurn::AssistantText {
        text: "November was 112.40 GBP [1].".into(),
    });
    service
        .session()
        .commit_conversation(ConversationCommit {
            request_id: run.request_id.clone(),
            transcript: transcript,
            pinned_catalogue: Some(PinnedCatalogue {
                fingerprint: "bulk_fake,list_tools".into(),
                call_id: "call-list-tools-0".into(),
                result_text: "PINNED TOOL REF".into(),
                model_tool_names: vec!["bulk_fake".into()],
            }),
            summary: None,
            system_prompt: "SYSTEM".into(),
        })
        .unwrap();
    service.session().retire(&run.request_id).unwrap();
    run.request_id
}

#[test]
fn summary_validation_strips_unknown_references_and_enforces_headings_and_budget() {
    let references = ReferenceStore::new();
    references
        .assign(MessageIdentity {
            message_id: "msg-1".into(),
            thread_id: "thr-1".into(),
            sender: "a@example.com".into(),
            subject: "Bill".into(),
            sent_at: 100,
        })
        .unwrap();

    let stripped = strip_unknown_references(
        "Known [1], bogus [99], zero [0], text [abc], end [42]",
        &references,
    );
    assert_eq!(stripped, "Known [1], bogus, zero, text [abc], end");

    let budget = SummaryBudget {
        word_limit: 50,
        max_tokens: 200,
    };
    let good = validate_summary(&valid_summary("Asked about bill [1]"), &references, budget).unwrap();
    assert!(good.contains("[1]"));
    assert!(!good.contains("[99]"));

    assert!(validate_summary("   ", &references, budget).is_none());
    assert!(validate_summary("FACTS FOUND\n- [1]", &references, budget).is_none());
    let wrong_order = "FACTS FOUND\n- a\nQUESTIONS AND ANSWERS\n- b\nSEARCHES WITH NO RESULTS\n- none\nUNFINISHED\n- none";
    assert!(validate_summary(wrong_order, &references, budget).is_none());
    let over_words = validate_summary(
        &valid_summary(&"word ".repeat(60)),
        &references,
        budget,
    );
    assert!(over_words.is_none());
}

#[tokio::test]
async fn earlier_questions_compaction_summarises_strips_unknown_refs_and_folds_earlier_summary() {
    let server = MockServer::start().await;
    let captured = mount_script(
        &server,
        vec![
            json_completion_response(&valid_summary("Asked November bill [1]")),
            sse_response(&sse_text("Still referencing November [1].")),
            json_completion_response(&valid_summary("Folded November and follow-up [1]")),
            sse_response(&sse_text("Third answer [1].")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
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
    seed_large_earlier_conversation(&fixture.service, SUMMARISABLE_HISTORY_CHARS);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeBulkTool));

    let second_request = start_bulk_question(&fixture, &registry, "Remind me what I paid?").await;
    let after_q2 = wait_for_done(&fixture.events, 1).await;
    assert_first_earlier_compaction(&after_q2, &captured);
    let readings = after_q2
        .iter()
        .filter(|event| event["kind"] == "contextUsage");
    assert_eq!(readings.count(), 1);

    inflate_current_session(&fixture.service, &second_request);
    start_bulk_question(&fixture, &registry, "Third question").await;
    let after_q3 = wait_for_done(&fixture.events, 2).await;

    let comp_finishes: Vec<&Value> = after_q3
        .iter()
        .filter(|item| item["kind"] == "compactionFinished")
        .collect();
    assert_eq!(comp_finishes.len(), 2);
    assert_eq!(comp_finishes[1]["foldsEarlierSummary"], true);
    let second_compaction_body = captured.lock().unwrap()[2].to_string();
    assert!(second_compaction_body.contains("EARLIER SUMMARY:"));
}

fn assert_first_earlier_compaction(after_q2: &[Value], captured: &Arc<Mutex<Vec<Value>>>) {
    let comp_start = after_q2
        .iter()
        .find(|item| item["kind"] == "compactionStarted")
        .unwrap();
    assert_eq!(comp_start["scope"], "earlierQuestions");
    assert!(comp_start["round"].is_null());

    let comp_done = after_q2
        .iter()
        .find(|item| item["kind"] == "compactionFinished")
        .unwrap();
    assert_eq!(comp_done["mode"], "summarised");
    assert_eq!(comp_done["foldsEarlierSummary"], false);
    assert!(comp_done["summary"].as_str().unwrap().contains("[1]"));
    assert!(!comp_done["summary"].as_str().unwrap().contains("[99]"));

    let sources = after_q2
        .iter()
        .find(|item| item["kind"] == "sources")
        .unwrap()["sources"]
        .as_array()
        .unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["reference"], 1);

    let requests_so_far = captured.lock().unwrap().clone();
    assert_eq!(requests_so_far[0]["stream"], false);
    assert!(requests_so_far[0].get("tools").is_none());
    assert!(requests_so_far[0].get("reasoning_effort").is_some());
    let round_messages = requests_so_far[1]["messages"].as_array().unwrap();
    assert!(round_messages[0]["content"]
        .as_str()
        .unwrap()
        .contains("# Summary of the earlier conversation"));
    assert_eq!(round_messages[1]["role"], "user");
    assert_eq!(round_messages[2]["tool_calls"][0]["function"]["name"], "list_tools");
}

fn inflate_current_session(service: &AiService, latest_request_id: &str) {
    let snapshot = service.session().snapshot().unwrap();
    let mut inflated = snapshot.transcript;
    inflated.push_turn(TranscriptTurn::AssistantText {
        text: "w".repeat(SUMMARISABLE_HISTORY_CHARS),
    });
    service
        .session()
        .commit_conversation(ConversationCommit {
            request_id: latest_request_id.to_owned(),
            transcript: inflated,
            pinned_catalogue: snapshot.pinned_catalogue,
            summary: snapshot.summary,
            system_prompt: snapshot.system_prompt.unwrap(),
        })
        .unwrap();
}

struct StreamSplitResponder {
    stream_counter: AtomicUsize,
    stream_responses: Vec<ResponseTemplate>,
    compaction_response: ResponseTemplate,
    captured: Arc<Mutex<Vec<Value>>>,
}

impl Respond for StreamSplitResponder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let parsed: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let is_compaction = parsed.get("stream") == Some(&Value::Bool(false));
        self.captured.lock().unwrap().push(parsed);
        if is_compaction {
            return self.compaction_response.clone();
        }
        let index = self.stream_counter.fetch_add(1, Ordering::SeqCst);
        self.stream_responses
            .get(index)
            .cloned()
            .unwrap_or_else(|| sse_response(&sse_text("fallback")))
    }
}

#[tokio::test]
async fn current_question_compaction_and_mechanical_fallback_on_invalid_summary_work() {
    let server = MockServer::start().await;
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(StreamSplitResponder {
            stream_counter: AtomicUsize::new(0),
            stream_responses: vec![
                sse_response(&sse_tool_call("c1", "bulk_fake", "{\"tag\":\"p1\",\"size\":20000}")),
                sse_response(&sse_tool_call("c2", "bulk_fake", "{\"tag\":\"p2\",\"size\":20000}")),
                sse_response(&sse_tool_call("c3", "bulk_fake", "{\"tag\":\"p3\",\"size\":20000}")),
                sse_response(&sse_tool_call("c4", "bulk_fake", "{\"tag\":\"p4\",\"size\":20000}")),
                sse_response(&sse_tool_call("c5", "bulk_fake", "{\"tag\":\"p5\",\"size\":20000}")),
                sse_response(&sse_tool_call("c6", "bulk_fake", "{\"tag\":\"p6\",\"size\":20000}")),
                sse_response(&sse_tool_call("c7", "bulk_fake", "{\"tag\":\"p1\",\"size\":20000}")),
                sse_response(&sse_text("Recovered via fallback [1].")),
            ],
            compaction_response: json_completion_response("invalid summary without headings"),
            captured: Arc::clone(&captured),
        })
        .mount(&server)
        .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeBulkTool));

    start_bulk_question(&fixture, &registry, "Inspect many large results").await;

    let events = wait_for_done(&fixture.events, 1).await;
    let comp_start = events
        .iter()
        .find(|item| item["kind"] == "compactionStarted")
        .unwrap();
    assert_eq!(comp_start["scope"], "currentQuestion");
    assert!(comp_start["round"].as_u64().is_some());

    let comp_done = events
        .iter()
        .find(|item| item["kind"] == "compactionFinished")
        .unwrap();
    assert_eq!(comp_done["mode"], "fallback");
    assert!(comp_done["summary"].is_null());

    let rerun_p1 = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c7")
        .unwrap();
    assert_eq!(rerun_p1["outcome"], "done");
    assert_eq!(events.last().unwrap()["outcome"], "complete");

    let all_bodies = captured.lock().unwrap().clone();
    assert!(all_bodies
        .iter()
        .any(|body| body.to_string().contains("Earlier result removed to save space")));
}

fn store_seeded_billing_message(storage: &Storage) {
    let connection = storage.connection().unwrap();
    MessageRepository::write_full_state(
        &connection,
        &Message {
            sender: "Northgrid <billing@northgrid.co.uk>".into(),
            subject: "November bill".into(),
            plain_body: Some("Your November bill total is 112.40 GBP.".into()),
            ..crate::support::message("acc-1", "msg-1", "thr-1")
        },
    )
    .unwrap();
    ThreadRepository::recompute(&connection, "acc-1", "thr-1").unwrap();
}

fn bulk_round_responses(count: usize) -> Vec<ResponseTemplate> {
    (1..=count)
        .map(|index| {
            let arguments = format!("{{\"tag\":\"bulk{index}\",\"size\":20000}}");
            sse_response(&sse_tool_call(
                &format!("bulk-{index}"),
                "bulk_fake",
                &arguments,
            ))
        })
        .collect()
}

#[tokio::test]
async fn fallback_stub_of_a_reread_email_lists_its_reference_while_the_event_reports_none_new() {
    let server = MockServer::start().await;
    let captured: Arc<Mutex<Vec<Value>>> = Arc::default();
    let mut stream_responses = vec![sse_response(&sse_tool_call(
        "read-1",
        "read_message",
        "{\"ref\":1}",
    ))];
    stream_responses.extend(bulk_round_responses(BULK_ROUNDS_UNTIL_COMPACTION));
    stream_responses.push(sse_response(&sse_text("The bill was 112.40 GBP [1].")));
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(StreamSplitResponder {
            stream_counter: AtomicUsize::new(0),
            stream_responses: stream_responses,
            compaction_response: json_completion_response("invalid summary without headings"),
            captured: Arc::clone(&captured),
        })
        .mount(&server)
        .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    store_seeded_billing_message(&fixture.service.storage());
    seed_large_earlier_conversation(&fixture.service, 0);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeBulkTool));

    start_bulk_question(&fixture, &registry, "Read the November bill again").await;
    let events = wait_for_done(&fixture.events, 1).await;

    let read_finished = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "read-1")
        .unwrap();
    assert_eq!(read_finished["outcome"], "done");
    assert_eq!(read_finished["references"], json!([]));
    assert!(
        events
            .iter()
            .any(|item| item["kind"] == "compactionFinished")
    );
    let all_bodies = captured.lock().unwrap().clone();
    assert!(all_bodies.iter().any(|body| {
        body.to_string()
            .contains("Tool: read_message. Emails it showed: [1].")
    }));
}

#[tokio::test]
async fn provider_overflow_recovers_once_and_fails_on_second_overflow() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": {"message": "maximum context length exceeded"}})),
            json_completion_response(&valid_summary("Compressed after overflow [1]")),
            sse_response(&sse_text("Recovered after overflow [1].")),
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": {"message": "context_length_exceeded"}})),
            json_completion_response(&valid_summary("Compressed again [1]")),
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": {"message": "context_length_exceeded"}})),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    seed_large_earlier_conversation(&fixture.service, 500);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeBulkTool));

    start_bulk_question(&fixture, &registry, "First overflow question").await;
    let after_first = wait_for_done(&fixture.events, 1).await;
    assert_eq!(after_first.last().unwrap()["outcome"], "complete");

    let waits: Vec<_> = after_first.iter().filter(|event| event["kind"] == "modelWaiting").collect();
    assert_eq!(waits.len(), 2);
    assert_eq!(waits[0], waits[1]);
    assert_eq!(waits[0]["phase"], "model");
    assert_eq!(after_first.iter().filter(|event| event["kind"] == "contextUsage").count(), 1);

    start_bulk_question(&fixture, &registry, "Second overflow question").await;
    let after_second = wait_for_done(&fixture.events, 2).await;
    let last_done = after_second.last().unwrap();
    assert_eq!(last_done["outcome"], "failed");
    assert_eq!(last_done["error"]["kind"], "contextExceeded");
}

struct DirectCompaction {
    provider: Provider,
    emitter: ChatEventEmitter<tauri::test::MockRuntime>,
    cancel: AtomicBool,
    cancel_notify: Notify,
    part_counter: AtomicUsize,
    references: ReferenceStore,
    budgets: ContextBudgets,
}

impl DirectCompaction {
    fn new(fixture: &CompactionFixture, server: &MockServer, context_window: usize) -> Self {
        Self {
            provider: Provider::new(&format!("{}/v1", server.uri()), None).unwrap(),
            emitter: ChatEventEmitter::new(
                fixture.app.handle().clone(),
                EventIdentity {
                    request_id: "req-direct".into(),
                    session_id: "sess-1".into(),
                    account_id: "acc-1".into(),
                },
            ),
            cancel: AtomicBool::new(false),
            cancel_notify: Notify::new(),
            part_counter: AtomicUsize::new(0),
            references: ReferenceStore::new(),
            budgets: ContextBudgets::derive(context_window, Thinking::OFF, 0),
        }
    }

    fn context(&self) -> CompactionContext<'_, tauri::test::MockRuntime> {
        CompactionContext {
            provider: &self.provider,
            model: "tiny",
            user_email: "me@example.com",
            base_system_prompt: "SYSTEM",
            pinned: None,
            tool_definitions: None,
            references: &self.references,
            budgets: self.budgets,
            round: 1,
            cancel: &self.cancel,
            cancel_notify: &self.cancel_notify,
            emitter: &self.emitter,
            part_counter: &self.part_counter,
        }
    }
}

struct SeededResult<'a> {
    tag: &'a str,
    marker: &'a str,
    filler_chars: usize,
    reference: usize,
}

fn seeded_tool_round(result: SeededResult<'_>) -> TranscriptTurn {
    let call_id = format!("call-{}", result.tag);
    let canonical_key = format!("{{\"size\":0,\"tag\":\"{}\"}}", result.tag);
    TranscriptTurn::ToolRound {
        interim_text: None,
        calls: vec![ToolCallRecord {
            call_id: call_id.clone(),
            tool: "bulk_fake".into(),
            raw_arguments: format!("{{\"tag\":\"{}\"}}", result.tag),
            canonical_key: Some(canonical_key.clone()),
            input_json: json!({"tag": result.tag, "size": 0}),
        }],
        results: vec![ToolResultRecord {
            call_id: call_id,
            tool: "bulk_fake".into(),
            canonical_key: Some(canonical_key),
            content: format!(
                "[{}] {} {}",
                result.reference,
                result.marker,
                "a".repeat(result.filler_chars)
            ),
            shown_references: vec![result.reference],
            intact: true,
        }],
    }
}

fn current_turns(state: &CompactionState) -> Vec<TranscriptTurn> {
    state.transcript.current_exchange().unwrap().turns.clone()
}

fn round_result(turn: &TranscriptTurn) -> &ToolResultRecord {
    let TranscriptTurn::ToolRound { results, .. } = turn else {
        panic!("expected a tool round, got {turn:?}");
    };
    &results[0]
}

#[tokio::test]
async fn terminal_compaction_failure_emits_failed_mode_then_context_exceeded_done() {
    let server = MockServer::start().await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let direct = DirectCompaction::new(&fixture, &server, 200);
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only("q".repeat(1_500)));
    let mut state = CompactionState {
        transcript: transcript,
        summary: None,
    };
    let outcome = compact_to_fit(&direct.context(), &mut state).await;
    assert_eq!(outcome, CompactionOutcome::Failed);

    let events = fixture.events.lock().unwrap().clone();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["kind"], "compactionStarted");
    assert_eq!(events[1]["kind"], "compactionFinished");
    assert_eq!(events[1]["mode"], "failed");
}

fn forced_answer_state() -> CompactionState {
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only("Forced question"));
    transcript.push_turn(seeded_tool_round(SeededResult {
        tag: "older",
        marker: "OLDER-ROUND",
        filler_chars: 7_000,
        reference: 1,
    }));
    transcript.push_turn(seeded_tool_round(SeededResult {
        tag: "latest",
        marker: "LATEST-ROUND",
        filler_chars: 7_000,
        reference: 2,
    }));
    transcript.push_turn(TranscriptTurn::UserNotice {
        text: ROUND_LIMIT_PROMPT.to_owned(),
    });
    CompactionState {
        transcript: transcript,
        summary: None,
    }
}

#[tokio::test]
async fn forced_answer_compaction_keeps_the_last_tool_round_through_summary_and_fallback() {
    let server = MockServer::start().await;
    let captured = mount_script(
        &server,
        vec![
            json_completion_response(&valid_summary("Older round summarised")),
            json_completion_response("invalid summary without headings"),
        ],
    )
    .await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let direct = DirectCompaction::new(&fixture, &server, FORCED_ANSWER_WINDOW_TOKENS);

    let mut summarised = forced_answer_state();
    let summarised_outcome = compact_to_fit(&direct.context(), &mut summarised).await;
    assert_eq!(summarised_outcome, CompactionOutcome::Ready);
    assert!(summarised.summary.is_some());
    let summarised_turns = current_turns(&summarised);
    assert_eq!(summarised_turns.len(), 2);
    assert!(
        round_result(&summarised_turns[0])
            .content
            .contains("LATEST-ROUND")
    );
    assert!(round_result(&summarised_turns[0]).intact);
    let summary_request = captured.lock().unwrap()[0].to_string();
    assert!(summary_request.contains("OLDER-ROUND"));
    assert!(!summary_request.contains("LATEST-ROUND"));

    let mut fallen_back = forced_answer_state();
    let fallback_outcome = compact_to_fit(&direct.context(), &mut fallen_back).await;
    assert_eq!(fallback_outcome, CompactionOutcome::Ready);
    assert!(fallen_back.summary.is_none());
    let fallback_turns = current_turns(&fallen_back);
    assert_eq!(fallback_turns.len(), 3);
    assert!(!round_result(&fallback_turns[0]).intact);
    assert!(
        round_result(&fallback_turns[0])
            .content
            .contains("Emails it showed: [1].")
    );
    assert!(round_result(&fallback_turns[1]).intact);
    assert!(
        round_result(&fallback_turns[1])
            .content
            .contains("LATEST-ROUND")
    );
    assert_eq!(
        fallback_turns[2],
        TranscriptTurn::UserNotice {
            text: ROUND_LIMIT_PROMPT.to_owned(),
        }
    );
}

fn ordinary_overflow_state(latest_filler_chars: usize) -> CompactionState {
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only("Ordinary question"));
    transcript.push_turn(seeded_tool_round(SeededResult {
        tag: "first",
        marker: "FIRST-ROUND",
        filler_chars: 3_500,
        reference: 1,
    }));
    transcript.push_turn(seeded_tool_round(SeededResult {
        tag: "second",
        marker: "SECOND-ROUND",
        filler_chars: 3_500,
        reference: 2,
    }));
    transcript.push_turn(seeded_tool_round(SeededResult {
        tag: "newest",
        marker: "NEWEST-ROUND",
        filler_chars: latest_filler_chars,
        reference: 3,
    }));
    CompactionState {
        transcript: transcript,
        summary: None,
    }
}

#[tokio::test]
async fn ordinary_overflow_fallback_stubs_older_rounds_and_never_the_newest_round() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![ResponseTemplate::new(500), ResponseTemplate::new(500)],
    )
    .await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let direct = DirectCompaction::new(&fixture, &server, ORDINARY_OVERFLOW_WINDOW_TOKENS);

    let mut recoverable = ordinary_overflow_state(NEWEST_ROUND_FITTING_CHARS);
    let recovered = compact_to_fit(&direct.context(), &mut recoverable).await;
    assert_eq!(recovered, CompactionOutcome::Ready);
    let recovered_turns = current_turns(&recoverable);
    assert_eq!(recovered_turns.len(), 3);
    assert!(
        round_result(&recovered_turns[0])
            .content
            .contains("Tool: bulk_fake. Emails it showed: [1].")
    );
    assert!(
        round_result(&recovered_turns[1])
            .content
            .contains("Tool: bulk_fake. Emails it showed: [2].")
    );
    assert!(round_result(&recovered_turns[2]).intact);
    assert!(
        round_result(&recovered_turns[2])
            .content
            .contains("NEWEST-ROUND")
    );

    let mut unrecoverable = ordinary_overflow_state(NEWEST_ROUND_OVERSIZED_CHARS);
    let failed = compact_to_fit(&direct.context(), &mut unrecoverable).await;
    assert_eq!(failed, CompactionOutcome::Failed);
    let remaining_turns = current_turns(&unrecoverable);
    assert_eq!(remaining_turns.len(), 1);
    assert!(round_result(&remaining_turns[0]).intact);
    assert!(
        round_result(&remaining_turns[0])
            .content
            .contains("NEWEST-ROUND")
    );
}

fn earlier_exchange(question: &str, result: SeededResult<'_>) -> Transcript {
    let mut transcript = Transcript::new();
    transcript.push_exchange(crate::support::question_only(question));
    transcript.push_turn(seeded_tool_round(result));
    transcript.push_turn(TranscriptTurn::AssistantText {
        text: format!("Answered {question}"),
    });
    transcript
}

fn append_exchanges(target: &mut Transcript, source: Transcript) {
    for exchange in source.exchanges() {
        target.push_exchange(crate::support::question_only(exchange.question.clone()));
        for turn in &exchange.turns {
            target.push_turn(turn.clone());
        }
    }
}

#[tokio::test]
async fn summary_request_shrinks_to_the_oldest_exchanges_that_fit_the_window() {
    let server = MockServer::start().await;
    let captured = mount_script(
        &server,
        vec![json_completion_response(&valid_summary(
            "Oldest exchange only",
        ))],
    )
    .await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let direct = DirectCompaction::new(&fixture, &server, SUMMARY_PREFLIGHT_WINDOW_TOKENS);
    let mut transcript = earlier_exchange(
        "Oldest question",
        SeededResult {
            tag: "oldest",
            marker: "OLDEST-EXCHANGE",
            filler_chars: 2_000,
            reference: 1,
        },
    );
    append_exchanges(
        &mut transcript,
        earlier_exchange(
            "Newer question",
            SeededResult {
                tag: "newer",
                marker: "NEWER-EXCHANGE",
                filler_chars: 17_000,
                reference: 2,
            },
        ),
    );
    transcript.push_exchange(crate::support::question_only("Current question"));
    let mut state = CompactionState {
        transcript: transcript,
        summary: None,
    };

    let outcome = compact_to_fit(&direct.context(), &mut state).await;

    assert_eq!(outcome, CompactionOutcome::Ready);
    let requests = captured.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let summary_request = requests[0].to_string();
    assert!(summary_request.contains("OLDEST-EXCHANGE"));
    assert!(!summary_request.contains("NEWER-EXCHANGE"));
    let retained_questions: Vec<String> = state
        .transcript
        .exchanges()
        .iter()
        .map(|exchange| exchange.question.clone())
        .collect();
    assert_eq!(
        retained_questions,
        vec!["Newer question", "Current question"]
    );
    assert!(state.summary.is_some());
}

#[tokio::test]
async fn oversized_summary_request_is_never_sent_and_falls_back_mechanically() {
    let server = MockServer::start().await;
    let captured = mount_script(
        &server,
        vec![json_completion_response(&valid_summary(
            "Must never be requested",
        ))],
    )
    .await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let direct = DirectCompaction::new(&fixture, &server, SUMMARY_PREFLIGHT_WINDOW_TOKENS);
    let mut transcript = earlier_exchange(
        "Huge question",
        SeededResult {
            tag: "huge",
            marker: "HUGE-EXCHANGE",
            filler_chars: 22_000,
            reference: 1,
        },
    );
    transcript.push_exchange(crate::support::question_only("Current question"));
    let mut state = CompactionState {
        transcript: transcript,
        summary: None,
    };

    let outcome = compact_to_fit(&direct.context(), &mut state).await;

    assert_eq!(outcome, CompactionOutcome::Ready);
    assert!(captured.lock().unwrap().is_empty());
    assert!(state.summary.is_none());
    let events = fixture.events.lock().unwrap().clone();
    let finished = events
        .iter()
        .find(|item| item["kind"] == "compactionFinished")
        .unwrap();
    assert_eq!(finished["mode"], "fallback");
}

#[tokio::test]
async fn stop_mid_compaction_cancels_immediately_without_emitting_compaction_finished_or_sources() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![ResponseTemplate::new(200)
            .set_delay(Duration::from_secs(5))
            .set_body_json(json!({
                "choices": [{
                    "message": {"role": "assistant", "content": valid_summary("Too slow")},
                    "finish_reason": "stop",
                }]
            }))],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    seed_large_earlier_conversation(&fixture.service, SUMMARISABLE_HISTORY_CHARS);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeBulkTool));

    let request_id = start_bulk_question(&fixture, &registry, "Cancel during compaction").await;
    wait_for_event_kind(&fixture.events, "compactionStarted").await;
    assert!(fixture.service.session().cancel(&request_id).unwrap());

    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(events.last().unwrap()["outcome"], "stopped");
    assert!(!events.iter().any(|item| item["kind"] == "compactionFinished"));
    assert!(!events.iter().any(|item| item["kind"] == "sources"));
}

#[tokio::test]
async fn compaction_provider_error_falls_back_by_dropping_oldest_exchanges_when_needed() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            ResponseTemplate::new(500),
            sse_response(&sse_text("Answered after dropping old exchange.")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let seed_request = seed_large_earlier_conversation(&fixture.service, 500);
    inflate_current_session(&fixture.service, &seed_request);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeBulkTool));

    start_bulk_question(&fixture, &registry, "After provider error").await;
    let events = wait_for_done(&fixture.events, 1).await;
    let comp_done = events
        .iter()
        .find(|item| item["kind"] == "compactionFinished")
        .unwrap();
    assert_eq!(comp_done["mode"], "fallback");
    assert!(
        comp_done["messagesAfter"].as_u64().unwrap()
            < comp_done["messagesBefore"].as_u64().unwrap()
    );
    assert_eq!(events.last().unwrap()["outcome"], "complete");
}
