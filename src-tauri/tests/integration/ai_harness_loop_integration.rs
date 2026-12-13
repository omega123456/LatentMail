use super::ai_harness_compaction_integration::{json_completion_response, valid_summary};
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
        commands::{self, StartAiChatPayload},
        harness::{
            budget::{effective_thinking, estimate_tokens, reply_reserve_tokens, HarnessLimits},
            references::MessageIdentity,
            session::{ConversationCommit, SessionBeginRequest},
            start_with,
            transcript::{Transcript, TranscriptTurn},
            HarnessConfig, StartRunInput,
        },
        provider::Thinking,
        tools::{
            parse_json_args, tool_schema, CanonicalInput, Tool, ToolContext, ToolDisplay,
            search_messages::{SearchMessagesArgs, SearchMessagesTool, SEARCH_MESSAGES_NAME, SEARCH_PAGE_SIZE},
            ToolFailure,
            ToolFuture, ToolOutcome, ToolRegistry,
        },
        AiService, BaseUrlUpdate, ChatModelUpdate, EnabledUpdate, ThinkingUpdate,
    },
    events::AI_CHAT_EVENT,
    ipc::{AppServices, CommandPayload},
    storage::{Account, AccountRepository, Storage, ThinkingLevel},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Listener, Manager, Runtime};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Barrier, Notify},
};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, Request, Respond, ResponseTemplate,
};

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LookupArgs {
    #[schemars(description = "Lookup key.")]
    key: String,
    #[schemars(description = "Optional page offset.")]
    #[serde(default)]
    offset: usize,
}

#[derive(Default)]
struct PendingLookup {
    started: Notify,
    dropped: AtomicBool,
}

struct LookupDropGuard<'a> {
    lookup: &'a PendingLookup,
}

impl Drop for LookupDropGuard<'_> {
    fn drop(&mut self) {
        self.lookup.dropped.store(true, Ordering::SeqCst);
    }
}

struct FakeLookupTool {
    executions: Arc<AtomicUsize>,
    pending: Option<Arc<PendingLookup>>,
}

impl FakeLookupTool {
    fn fast(executions: Arc<AtomicUsize>) -> Self {
        Self {
            executions: executions,
            pending: None,
        }
    }

    fn pending(lookup: &Arc<PendingLookup>) -> Self {
        Self {
            executions: Arc::default(),
            pending: Some(Arc::clone(lookup)),
        }
    }
}

impl<R: Runtime> Tool<R> for FakeLookupTool {
    fn name(&self) -> &'static str {
        "lookup_fake"
    }

    fn description(&self) -> &'static str {
        "Fake lookup tool for harness tests."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<LookupArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let mut parsed: LookupArgs =
            parse_json_args("lookup_fake", raw_arguments, "{\"key\":\"bill\"}")?;
        parsed.key = parsed.key.trim().to_owned();
        if parsed.key.is_empty() {
            return Err("Invalid arguments for lookup_fake: key is empty. Example: {\"key\":\"bill\"}".into());
        }
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(&self, input: &CanonicalInput, _context: &ToolContext<R>) -> Option<String> {
        input.json.get("query").or_else(|| input.json.get("key")).and_then(Value::as_str).map(str::to_owned)
    }

    fn execute<'a>(&'a self, context: &'a ToolContext<R>, input: &'a CanonicalInput) -> ToolFuture<'a> {
        let key = input
            .json
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let executions = Arc::clone(&self.executions);
        let references = context.references.clone();
        let open_thread = context.open_thread_id.clone();
        Box::pin(execute_fake_lookup(LookupRunSpec {
            key: key,
            executions: executions,
            pending: self.pending.clone(),
            references: references,
            open_thread: open_thread,
        }))
    }
}

struct LookupRunSpec {
    key: String,
    executions: Arc<AtomicUsize>,
    pending: Option<Arc<PendingLookup>>,
    references: latentmail_lib::ai::harness::references::ReferenceStore,
    open_thread: Option<String>,
}

async fn execute_fake_lookup(spec: LookupRunSpec) -> ToolOutcome {
    spec.executions.fetch_add(1, Ordering::SeqCst);
    if let Some(lookup) = spec.pending {
        let _guard = LookupDropGuard { lookup: &lookup };
        lookup.started.notify_one();
        return std::future::pending().await;
    }
    let assigned = spec
        .references
        .assign(MessageIdentity {
            message_id: format!("msg-{}", spec.key),
            thread_id: spec.open_thread.unwrap_or_else(|| format!("thr-{}", spec.key)),
            sender: format!("Sender {} <{}@example.com>", spec.key, spec.key),
            subject: format!("Subject {}", spec.key),
            sent_at: 1_700_000_000,
        })
        .unwrap();
    ToolOutcome::done(
        format!("[{}] Result for {}", assigned.reference, spec.key),
        ToolDisplay {
            target: Some(spec.key),
            count: Some(4),
            preview: vec![
                "line 1".into(),
                "line 2".into(),
                "line 3".into(),
                "line 4 should be trimmed".into(),
            ],
            more_count: 1,
            references: crate::support::displayed_reference(assigned),
            error: None,
            catalogue: None,
        },
    )
}

struct SyntheticSearch;

impl<R: Runtime> Tool<R> for SyntheticSearch {
    fn name(&self) -> &'static str {
        SEARCH_MESSAGES_NAME
    }

    fn description(&self) -> &'static str {
        "Search synthetic reports"
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<SearchMessagesArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        <SearchMessagesTool as Tool<R>>::parse(&SearchMessagesTool, raw_arguments)
    }

    fn display_target(&self, input: &CanonicalInput, context: &ToolContext<R>) -> Option<String> {
        SearchMessagesTool.display_target(input, context)
    }

    fn execute<'a>(&'a self, context: &'a ToolContext<R>, input: &'a CanonicalInput) -> ToolFuture<'a> {
        let arguments = serde_json::from_value(input.json.clone()).unwrap();
        Box::pin(async move { synthetic_page(context, arguments) })
    }
}

fn synthetic_page<R: Runtime>(context: &ToolContext<R>, arguments: SearchMessagesArgs) -> ToolOutcome {
    if arguments.query.starts_with("error") {
        return ToolOutcome::failed(ToolFailure::public("Unavailable".to_owned()), None);
    }
    let total = match arguments.query.as_str() {
        "empty" => 0,
        "wide" => SEARCH_PAGE_SIZE * 3,
        "changing" => SEARCH_PAGE_SIZE + arguments.offset,
        _ => SEARCH_PAGE_SIZE,
    };
    let mut display = ToolDisplay {
        count: (!arguments.query.starts_with("missing")).then_some(total),
        ..ToolDisplay::default()
    };
    let end = total.min(arguments.offset + SEARCH_PAGE_SIZE);
    for index in arguments.offset..end {
        let assigned = context.references.assign(MessageIdentity {
            message_id: format!("{}-report-{index}", arguments.query),
            thread_id: format!("thread-{index}"),
            sender: "Sender <sender@example.com>".into(),
            subject: format!("Report {index}"),
            sent_at: 0,
        }).unwrap();
        display.references.record(assigned);
    }
    ToolOutcome::done(format!("Synthetic rows: {:?}", display.references.shown), display)
}

fn search_response(query: &str, sort: &str, offset: usize) -> ResponseTemplate {
    let arguments = json!({"query":query,"sort":sort,"offset":offset}).to_string();
    sse_response(&sse_tool_calls(None, vec![("search", SEARCH_MESSAGES_NAME, &arguments)]))
}

struct SearchReplay {
    requests: Vec<Value>,
    events: Vec<Value>,
}

impl SearchReplay {
    fn prompt(&self, round: usize) -> String {
        self.requests[round - 1]["messages"].to_string()
    }

    fn assert_forced(&self, round: usize, outcome: &str) {
        assert_eq!(self.requests.len(), round);
        assert!(self.requests.iter().all(|request| request.get("tools").is_some()));
        let request = &self.requests[round - 1];
        assert_eq!(request["tools"], self.requests[0]["tools"]);
        assert_eq!(request["messages"].as_array().unwrap().last().unwrap()["content"], "Answer now.");
        let waits: Vec<_> = self.events.iter().filter(|event| event["phase"] == "finalAnswer").collect();
        assert_eq!(waits.len(), 1);
        assert_eq!(waits[0]["round"], round);
        let [sources, done] = self.events.last_chunk::<2>().unwrap();
        assert_eq!(sources["kind"], "sources");
        assert_eq!(sources["sources"][0]["reference"], 1);
        assert_eq!(done["outcome"], outcome);
        assert_eq!(done["finalRound"], round);
    }
}

async fn replay_searches(responses: Vec<ResponseTemplate>) -> SearchReplay {
    let server = MockServer::start().await;
    let captured = mount_script(&server, responses).await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    ask_search_question(&fixture).await;
    let events = wait_for_done(&fixture.events, 1).await;
    let requests = captured.lock().unwrap().clone();
    SearchReplay { requests, events }
}

async fn ask_search_question(fixture: &LoopFixture) {
    let registry = ToolRegistry::default_registry().with_tool(Arc::new(SyntheticSearch));
    start_with(StartRunInput {
        app: fixture.app.handle().clone(),
        service: &fixture.service,
        request: SessionBeginRequest {
            account_id: "acc-1",
            session_id: "sess-1",
            question: "Find reports",
            open_thread_id: None,
        },
        thinking_override: None,
    }, HarnessConfig { registry: registry, limits: HarnessLimits::default() }).await.unwrap();
}

const WARNING: &str = "Repeated searches added no new messages";
const REDIRECT: &str = "one untried search_messages page";

fn search_sequence(first_repeat: usize, alternative: bool) -> Vec<ResponseTemplate> {
    let mut script = Vec::new();
    if alternative {
        script.push(search_response("wide", "newest", 0));
    }
    while script.len() < first_repeat - 2 {
        script.push(search_response(&format!("label:Report{}", script.len()), "newest", 0));
    }
    script.push(search_response("  label:Report  ", "newest", 0));
    script.push(search_response("label:Report", "oldest", 0));
    script.push(search_response("label:Report", "newest", 0));
    script.push(search_response("label:Report", "oldest", 1));
    script
}

#[tokio::test]
async fn searches_warn_redirect_then_force_without_replaying_duplicate_rows() {
    let mut script = search_sequence(9, true);
    script.push(search_response("label:Report", "oldest", 1));
    script.push(sse_response(&sse_text("Report [1]")));
    let replay = replay_searches(script).await;
    assert!(!replay.prompt(10).contains(WARNING));
    assert_eq!(replay.prompt(11).matches(WARNING).count(), 1);
    assert!(!replay.prompt(11).contains(REDIRECT));
    let redirected = replay.prompt(12);
    assert_eq!(redirected.matches(REDIRECT).count(), 1);
    assert!(redirected.contains(r#"\"offset\":10"#));
    assert!(redirected.contains("No new messages. Earlier references"));
    assert_eq!(redirected.matches("Synthetic rows").count(), 9);
    let finish = replay.events.iter().find(|event| event["kind"] == "toolCallFinished" && event["round"] == 11).unwrap();
    assert_eq!(finish["outcome"], "done");
    assert_eq!(finish["count"], SEARCH_PAGE_SIZE);
    replay.assert_forced(13, "searchStalled");
}

#[tokio::test]
async fn redirect_recovers_on_an_overlapping_page_with_new_references() {
    let mut script = search_sequence(9, true);
    script.push(search_response("wide", "newest", 5));
    script.push(search_response("wide", "oldest", 5));
    script.push(sse_response(&sse_text("Found more [11]")));
    let replay = replay_searches(script).await;
    assert_eq!(replay.prompt(13).matches("Synthetic rows").count(), 10);
    assert_eq!(replay.prompt(14).matches("Synthetic rows").count(), 11);
    assert_eq!(replay.events.last().unwrap()["outcome"], "complete");
}

#[tokio::test]
async fn late_searches_stop_at_twenty_four_when_coverage_is_complete() {
    let mut script = search_sequence(22, false);
    script.push(sse_response(&sse_text("Report [1]")));
    let replay = replay_searches(script).await;
    assert!(replay.prompt(24).contains(WARNING));
    assert!(!replay.prompt(25).contains(REDIRECT));
    replay.assert_forced(25, "searchStalled");
}

#[tokio::test]
async fn late_recovery_round_preserves_the_hard_cap() {
    let mut script = search_sequence(22, true);
    script.push(search_response("label:Report", "oldest", 0));
    script.push(sse_response(&sse_text("Report [1]")));
    let replay = replay_searches(script).await;
    assert!(replay.prompt(25).contains(REDIRECT));
    replay.assert_forced(26, "roundLimit");
}

#[tokio::test]
async fn repeated_empty_searches_force_then_retry_without_tools_but_never_execute_a_tool_only_final() {
    let empty = search_response("empty", "newest", 0);
    let mut script = vec![empty; 3];
    script.push(search_response("ignored", "newest", 0));
    script.push(search_response("ignored again", "newest", 0));
    let replay = replay_searches(script).await;
    assert!(!replay.prompt(2).contains(WARNING));
    assert!(replay.prompt(3).contains(WARNING));
    assert_eq!(replay.requests.len(), 5);
    assert_eq!(replay.requests[3]["tools"], replay.requests[0]["tools"]);
    assert!(replay.requests[4].get("tools").is_none());
    assert_eq!(replay.requests[4]["messages"], replay.requests[3]["messages"]);
    assert_eq!(final_answer_wait_rounds(&replay.events), [4, 4]);
    let done = replay.events.last().unwrap();
    assert_eq!(done["outcome"], "failed");
    assert_eq!(done["error"]["kind"], "invalidResponse");
    assert!(!replay.events.iter().any(|event| event["round"] == 4 && event["kind"] == "toolCallStarted"));
}

#[tokio::test]
async fn a_forced_answer_that_calls_tools_is_asked_again_without_tools() {
    let empty = search_response("empty", "newest", 0);
    let mut script = vec![empty; 3];
    script.push(search_response("ignored", "newest", 0));
    script.push(sse_response(&sse_text("Nothing new turned up.")));
    let replay = replay_searches(script).await;
    assert_eq!(replay.requests.len(), 5);
    assert_eq!(replay.requests[3]["tools"], replay.requests[0]["tools"]);
    assert!(replay.requests[4].get("tools").is_none());
    assert_eq!(replay.requests[4]["messages"], replay.requests[3]["messages"]);
    assert_eq!(final_answer_wait_rounds(&replay.events), [4, 4]);
    assert!(!replay.events.iter().any(|event| event["round"] == 4 && event["kind"] == "toolCallStarted"));
    let done = replay.events.last().unwrap();
    assert_eq!(done["outcome"], "searchStalled");
    assert_eq!(done["finalRound"], 4);
}

fn final_answer_wait_rounds(events: &[Value]) -> Vec<u64> {
    events
        .iter()
        .filter(|event| event["phase"] == "finalAnswer")
        .filter_map(|event| event["round"].as_u64())
        .collect()
}

const ERROR_RETRY_NOTICE: &str = "returned an error twice in a row";

#[tokio::test]
async fn mixed_batches_changed_totals_and_failures_do_not_stall() {
    let mixed = sse_response(&sse_tool_calls(None, vec![
        ("c1", SEARCH_MESSAGES_NAME, r#"{"query":"changing"}"#),
        ("c2", SEARCH_MESSAGES_NAME, r#"{"offset":501}"#),
    ]));
    let mut script = vec![mixed, search_response("changing", "oldest", 0), search_response("changing", "oldest", 1)];
    for query in ["error one", "error two", "missing one", "missing two"] {
        script.push(search_response(query, "newest", 0));
    }
    script.push(sse_response(&sse_text("Done")));
    let replay = replay_searches(script).await;
    assert_round_starts_precede_its_finishes(&replay.events, 1);
    assert!(!replay.prompt(5).contains(ERROR_RETRY_NOTICE));
    assert_eq!(replay.prompt(6).matches(ERROR_RETRY_NOTICE).count(), 1);
    assert_eq!(replay.prompt(8).matches(ERROR_RETRY_NOTICE).count(), 1);
    assert!(!replay.prompt(8).contains(WARNING));
    assert_eq!(replay.events.last().unwrap()["outcome"], "complete");
}

fn overflow_and_summary() -> [ResponseTemplate; 2] {
    [
        ResponseTemplate::new(400).set_body_json(json!({"error":{"message":"context_length_exceeded"}})),
        json_completion_response(&valid_summary("Earlier reports [1]")),
    ]
}

#[tokio::test]
async fn replacing_current_evidence_clears_the_warning_and_page_coverage() {
    let mut script = search_sequence(9, false);
    let next_page = script.pop().unwrap();
    script.extend(overflow_and_summary());
    script.push(next_page);
    script.push(sse_response(&sse_text("Answer [1]")));
    let replay = replay_searches(script).await;
    let last = replay.requests.last().unwrap();
    assert!(last.get("tools").is_some());
    let latest = last["messages"].as_array().unwrap().last().unwrap();
    assert!(latest["content"].as_str().unwrap().starts_with("Synthetic rows"));
    assert_eq!(replay.events.last().unwrap()["outcome"], "complete");
}

#[tokio::test]
async fn new_questions_reset_progress_but_summarising_earlier_questions_does_not() {
    let mut script = search_sequence(9, false);
    script.pop();
    script.push(sse_response(&sse_text("First answer [1]")));
    let page = search_response("label:Report", "newest", 0);
    script.extend(vec![page.clone(); 3]);
    script.extend(overflow_and_summary());
    script.push(page);
    script.push(sse_response(&sse_text("Second answer [1]")));
    let server = MockServer::start().await;
    let captured = mount_script(&server, script).await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    ask_search_question(&fixture).await;
    wait_for_done(&fixture.events, 1).await;
    ask_search_question(&fixture).await;
    let events = wait_for_done(&fixture.events, 2).await;
    let requests = captured.lock().unwrap();
    assert_eq!(requests[12]["messages"].to_string().matches(WARNING).count(), 1);
    assert_eq!(requests[14]["messages"].to_string().matches(WARNING).count(), 2);
    assert_eq!(events.last().unwrap()["outcome"], "searchStalled");
    assert_eq!(events.last().unwrap()["finalRound"], 5);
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

pub(super) fn sse_tool_calls(interim: Option<&str>, calls: Vec<(&str, &str, &str)>) -> String {
    let mut output = String::new();
    if let Some(text) = interim {
        output.push_str(&sse_chunk(json!({"content": text}), None));
    }
    let tool_calls: Vec<Value> = calls
        .into_iter()
        .enumerate()
        .map(|(index, (call_id, name, args))| {
            json!({
                "index": index,
                "id": call_id,
                "function": {"name": name, "arguments": args},
            })
        })
        .collect();
    output.push_str(&sse_chunk(json!({"tool_calls": tool_calls}), None));
    output.push_str(&sse_chunk(json!({}), Some("tool_calls")));
    output.push_str("data: [DONE]\n\n");
    output
}

pub(super) struct LoopFixture {
    _directory: tempfile::TempDir,
    pub(super) app: tauri::App<tauri::test::MockRuntime>,
    pub(super) service: AiService,
    pub(super) events: Arc<Mutex<Vec<Value>>>,
}

pub(super) async fn build_fixture(base_url: &str) -> LoopFixture {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    AccountRepository::upsert(&storage.connection().unwrap(), &sample_account()).unwrap();
    let service = AiService::new(storage);
    let app = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    app.manage(service.clone());
    configure_ready_account(&app, &service, base_url).await;
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = Arc::clone(&events);
    app.listen(AI_CHAT_EVENT, move |event| {
        let parsed: Value = serde_json::from_str(event.payload()).unwrap();
        sink.lock().unwrap().push(parsed);
    });
    LoopFixture {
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
                model: Some("local-model".into()),
            },
        )
        .await
        .unwrap();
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

async fn wait_for_event_match(
    events: &Arc<Mutex<Vec<Value>>>,
    kind: &str,
    call_id: &str,
) {
    tokio::time::timeout(Duration::from_secs(1), poll_event_match(events, kind, call_id))
        .await
        .unwrap();
}

async fn poll_event_match(events: &Arc<Mutex<Vec<Value>>>, kind: &str, call_id: &str) {
    loop {
        let found = events
            .lock()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == kind && item["callId"] == call_id);
        if found {
            return;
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
        let found = events
            .lock()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == kind);
        if found {
            return;
        }
        tokio::task::yield_now().await;
    }
}

const HELD_STREAM_RESPONSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
const REQUEST_HEAD_TERMINATOR: &[u8] = b"\r\n\r\n";
const READ_BUFFER_BYTES: usize = 4096;

async fn start_held_stream_server(first_text: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve_held_streams(listener, first_text));
    format!("http://{address}/v1")
}

async fn serve_held_streams(listener: TcpListener, first_text: &'static str) {
    while let Ok((connection, _)) = listener.accept().await {
        tokio::spawn(hold_stream_after_first_delta(connection, first_text));
    }
}

async fn hold_stream_after_first_delta(mut connection: TcpStream, first_text: &str) {
    read_request_head(&mut connection).await;
    let first_delta = sse_chunk(json!({"content": first_text}), None);
    let opening = format!("{HELD_STREAM_RESPONSE_HEAD}{first_delta}");
    if connection.write_all(opening.as_bytes()).await.is_err() {
        return;
    }
    wait_for_client_to_close(&mut connection).await;
}

async fn read_request_head(connection: &mut TcpStream) {
    let mut received = Vec::new();
    let mut buffer = [0; READ_BUFFER_BYTES];
    while !contains_request_head_terminator(&received) {
        let read = connection.read(&mut buffer).await.unwrap_or_default();
        if read == 0 {
            return;
        }
        received.extend_from_slice(&buffer[..read]);
    }
}

fn contains_request_head_terminator(received: &[u8]) -> bool {
    received
        .windows(REQUEST_HEAD_TERMINATOR.len())
        .any(|window| window == REQUEST_HEAD_TERMINATOR)
}

async fn wait_for_client_to_close(connection: &mut TcpStream) {
    let mut buffer = [0; READ_BUFFER_BYTES];
    while connection.read(&mut buffer).await.unwrap_or_default() > 0 {}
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

#[tokio::test]
async fn native_multi_round_emits_ordered_events_sorted_cited_sources_and_capped_previews() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            sse_response(&sse_tool_calls(
                Some("Found first message [1]."),
                vec![("c1", "lookup_fake", "{\"key\":\"alpha\"}")],
            )),
            sse_response(&sse_tool_calls(
                None,
                vec![("c2", "lookup_fake", "{\"key\":\"beta\"}")],
            )),
            sse_response(&sse_text("Final cites [2] and unknown [99].")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let executions = Arc::new(AtomicUsize::new(0));
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::fast(Arc::clone(&executions))));

    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: "Check alpha and beta",
                open_thread_id: Some("open-thr"),
            },
            thinking_override: None,
        },
        HarnessConfig {
            registry: registry,
            limits: HarnessLimits::default(),
        },
    )
    .await
    .unwrap();

    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(executions.load(Ordering::SeqCst), 2);
    assert_multi_round_events(&events);
}

fn assert_multi_round_events(events: &[Value]) {
    assert_eq!(events[0]["kind"], "started");
    assert_eq!(events[1]["kind"], "toolCallStarted");
    assert_eq!(events[1]["round"], 0);
    assert_eq!(events[2]["kind"], "toolCallFinished");
    assert_eq!(events[2]["round"], 0);

    let first_lookup_done = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c1")
        .unwrap();
    assert_eq!(first_lookup_done["preview"].as_array().unwrap().len(), 3);

    let sources = events
        .iter()
        .find(|item| item["kind"] == "sources")
        .unwrap()["sources"]
        .as_array()
        .unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0]["reference"], 1);
    assert_eq!(sources[0]["threadId"], "open-thr");
    assert_eq!(sources[1]["reference"], 2);

    let final_text: String = events
        .iter()
        .filter(|item| item["kind"] == "textDelta" && item["round"] == 3)
        .filter_map(|item| item["text"].as_str())
        .collect();
    assert_eq!(final_text, "Final cites [2] and unknown [99].");

    let done = events.last().unwrap();
    assert_eq!(done["kind"], "done");
    assert_eq!(done["outcome"], "complete");
    assert_eq!(done["finalRound"], 3);
}

#[tokio::test]
async fn text_fallback_tool_calls_execute_replay_natively_and_hide_tags() {
    let server = MockServer::start().await;
    let captured = mount_script(
        &server,
        vec![
            sse_response(&sse_text(
                "Looking it up.<tool_call>{\"name\":\"lookup_fake\",\"arguments\":{\"key\":\"gamma\"}}</tool_call>",
            )),
            sse_response(&sse_text("Gamma is ready [1].")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let executions = Arc::new(AtomicUsize::new(0));
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::fast(Arc::clone(&executions))));

    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: "Check gamma",
                open_thread_id: None,
            },
            thinking_override: None,
        },
        HarnessConfig {
            registry: registry,
            limits: HarnessLimits::default(),
        },
    )
    .await
    .unwrap();

    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(executions.load(Ordering::SeqCst), 1);
    let visible: String = events
        .iter()
        .filter(|item| item["kind"] == "textDelta")
        .filter_map(|item| item["text"].as_str())
        .collect();
    assert!(!visible.contains("<tool_call>"));
    assert!(visible.contains("Gamma is ready [1]."));

    let requests = captured.lock().unwrap().clone();
    let round2_messages = requests[1]["messages"].as_array().unwrap();
    assert!(round2_messages
        .iter()
        .any(|msg| msg["role"] == "assistant" && msg["tool_calls"].is_array()));
    assert!(round2_messages
        .iter()
        .any(|msg| msg["role"] == "tool" && msg["content"].as_str().unwrap().contains("Result for gamma")));
}

#[tokio::test]
async fn round_limit_runs_final_round_tools_then_forces_answer_now_with_the_same_tools() {
    let server = MockServer::start().await;
    let captured = mount_script(
        &server,
        vec![
            sse_response(&sse_tool_calls(None, vec![("c1", "lookup_fake", "{\"key\":\"one\"}")])),
            sse_response(&sse_tool_calls(None, vec![("c2", "lookup_fake", "{\"key\":\"two\"}")])),
            sse_response(&sse_text("Forced summary citing [1] and [2].")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let executions = Arc::new(AtomicUsize::new(0));
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::fast(Arc::clone(&executions))));
    let limits = HarnessLimits {
        round_limit: 2,
        ..HarnessLimits::default()
    };

    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: "Keep looking",
                open_thread_id: None,
            },
            thinking_override: None,
        },
        HarnessConfig {
            registry: registry,
            limits: limits,
        },
    )
    .await
    .unwrap();

    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(executions.load(Ordering::SeqCst), 2);
    let done = events.last().unwrap();
    assert_eq!(done["outcome"], "roundLimit");
    assert_estimates_match_requests(&events, &captured.lock().unwrap());
    assert_eq!(done["finalRound"], 3);
    let sources = events
        .iter()
        .find(|item| item["kind"] == "sources")
        .unwrap()["sources"]
        .as_array()
        .unwrap();
    assert_eq!(sources.len(), 2);

    let requests = captured.lock().unwrap().clone();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2]["tools"], requests[0]["tools"]);
    let last_msg = requests[2]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last_msg["role"], "user");
    assert_eq!(last_msg["content"], "Answer now.");
}

#[tokio::test]
async fn six_calls_run_five_concurrently_cap_sixth_and_allow_sixth_next_round() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            sse_response(&sse_tool_calls(
                None,
                vec![
                    ("c1", "lookup_fake", "{\"key\":\"k1\"}"),
                    ("c2", "lookup_fake", "{\"key\":\"k2\"}"),
                    ("c3", "lookup_fake", "{\"key\":\"k3\"}"),
                    ("c4", "lookup_fake", "{\"key\":\"k4\"}"),
                    ("c5", "lookup_fake", "{\"key\":\"k5\"}"),
                    ("c6", "lookup_fake", "{\"key\":\"k6\"}"),
                ],
            )),
            sse_response(&sse_tool_calls(None, vec![("c7", "lookup_fake", "{\"key\":\"k6\"}")])),
            sse_response(&sse_text("All six handled [6].")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let executions = Arc::new(AtomicUsize::new(0));
    let counted_barrier_tool = Arc::new(BarrierOnFirstFiveTool {
        executions: Arc::clone(&executions),
        barrier: Arc::new(Barrier::new(5)),
    });
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(counted_barrier_tool);
    start_cancel_run(&fixture, &registry, "Run six tools").await;

    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(executions.load(Ordering::SeqCst), 6);
    let capped = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c6")
        .unwrap();
    assert_eq!(capped["outcome"], "failed");
    assert_eq!(
        capped["error"],
        "Too many tool calls at once. Call at most 5 tools per round."
    );
    let retry_sixth = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c7")
        .unwrap();
    assert_eq!(retry_sixth["outcome"], "done");
}

struct BarrierOnFirstFiveTool {
    executions: Arc<AtomicUsize>,
    barrier: Arc<Barrier>,
}

impl<R: Runtime> Tool<R> for BarrierOnFirstFiveTool {
    fn name(&self) -> &'static str {
        "lookup_fake"
    }

    fn description(&self) -> &'static str {
        "Proves first five calls execute concurrently."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<LookupArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let mut parsed: LookupArgs = parse_json_args("lookup_fake", raw_arguments, "{\"key\":\"a\"}")?;
        parsed.key = parsed.key.trim().to_owned();
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(&self, input: &CanonicalInput, _context: &ToolContext<R>) -> Option<String> {
        input.json.get("key").and_then(Value::as_str).map(str::to_owned)
    }

    fn execute<'a>(&'a self, context: &'a ToolContext<R>, input: &'a CanonicalInput) -> ToolFuture<'a> {
        let key = input.json["key"].as_str().unwrap_or_default().to_owned();
        let count = self.executions.fetch_add(1, Ordering::SeqCst);
        let barrier = Arc::clone(&self.barrier);
        let references = context.references.clone();
        Box::pin(execute_barrier_tool(
            key,
            count,
            BarrierToolRefs {
                barrier: barrier,
                references: references,
            },
        ))
    }
}

struct BarrierToolRefs {
    barrier: Arc<Barrier>,
    references: latentmail_lib::ai::harness::references::ReferenceStore,
}

async fn execute_barrier_tool(key: String, count: usize, refs: BarrierToolRefs) -> ToolOutcome {
    if count < 5 {
        refs.barrier.wait().await;
    }
    let assigned = refs
        .references
        .assign(MessageIdentity {
            message_id: format!("msg-{key}"),
            thread_id: format!("thr-{key}"),
            sender: "s@example.com".into(),
            subject: key.clone(),
            sent_at: 100,
        })
        .unwrap();
    ToolOutcome::done(
        format!("[{}] {key}", assigned.reference),
        ToolDisplay {
            target: Some(key),
            count: Some(1),
            preview: vec![],
            more_count: 0,
            references: crate::support::displayed_reference(assigned),
            error: None,
            catalogue: None,
        },
    )
}

#[tokio::test]
async fn same_round_and_later_repeats_are_refused_and_followup_reruns_as_specified() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            sse_response(&sse_tool_calls(
                None,
                vec![
                    ("c1", "lookup_fake", "{\"key\":\"  bill  \"}"),
                    ("c2", "lookup_fake", "{\"offset\":0,\"key\":\"bill\"}"),
                    ("c3", "does_not_exist", "{}"),
                    ("c4", "lookup_fake", "{\"key\":\"\"}"),
                ],
            )),
            sse_response(&sse_tool_calls(
                None,
                vec![("c5", "lookup_fake", "{\"key\":\"bill\",\"offset\":0}")],
            )),
            sse_response(&sse_text("Done Q1 [1].")),
            sse_response(&sse_tool_calls(
                None,
                vec![("c6", "lookup_fake", "{\"key\":\"bill\"}")],
            )),
            sse_response(&sse_text("Done Q2 [1].")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let executions = Arc::new(AtomicUsize::new(0));
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::fast(Arc::clone(&executions))));

    for question in ["Q1", "Q2"] {
        start_with(
            StartRunInput {
                app: fixture.app.handle().clone(),
                service: &fixture.service,
                request: SessionBeginRequest {
                    account_id: "acc-1",
                    session_id: "sess-1",
                    question: question,
                    open_thread_id: None,
                },
                thinking_override: None,
            },
            HarnessConfig {
                registry: registry.clone(),
                limits: HarnessLimits::default(),
            },
        )
        .await
        .unwrap();
        let expected_done = match question {
            "Q1" => 1,
            _ => 2,
        };
        wait_for_done(&fixture.events, expected_done).await;
    }

    let events = fixture.events.lock().unwrap().clone();
    assert_eq!(executions.load(Ordering::SeqCst), 2);
    assert_repeat_and_validation_events(&events);
}

fn finished_row<'a>(events: &'a [Value], call_id: &str) -> &'a Value {
    events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == call_id)
        .unwrap()
}

fn assert_repeat_and_validation_events(events: &[Value]) {
    let first = finished_row(events, "c1");
    assert_eq!(first["outcome"], "done");
    assert_eq!(first["error"], Value::Null);
    let same_round_repeat = finished_row(events, "c2");
    assert_eq!(same_round_repeat["outcome"], "failed");
    assert_eq!(
        same_round_repeat["error"],
        "You already called lookup_fake with this input in this round. Use that call's result."
    );
    let refused = finished_row(events, "c5");
    assert_eq!(refused["outcome"], "failed");
    assert_eq!(
        refused["error"],
        "You already called lookup_fake with this input. Its result is earlier in the conversation."
    );
    let unknown = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c3")
        .unwrap();
    assert_eq!(unknown["outcome"], "failed");
    assert!(unknown["error"].as_str().unwrap().contains("Unknown tool"));

    let invalid = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c4")
        .unwrap();
    assert_eq!(invalid["outcome"], "failed");
    assert!(invalid["error"].as_str().unwrap().contains("Invalid arguments"));

    let followup = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c6")
        .unwrap();
    assert_eq!(followup["outcome"], "done");
}

#[tokio::test]
async fn a_rounds_starts_precede_its_first_finish_and_results_keep_call_order() {
    let server = MockServer::start().await;
    let captured = mount_script(
        &server,
        vec![
            sse_response(&sse_tool_calls(
                None,
                vec![
                    ("c1", "does_not_exist", "{}"),
                    ("c2", "lookup_fake", "{\"key\":\"alpha\"}"),
                ],
            )),
            sse_response(&sse_text("Done [1].")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::fast(Arc::default())));
    start_cancel_run(&fixture, &registry, "Mixed round").await;

    let events = wait_for_done(&fixture.events, 1).await;
    assert_round_starts_precede_its_finishes(&events, MIXED_ROUND);
    let follow_up_request = captured.lock().unwrap()[1].clone();
    assert_eq!(tool_result_call_ids(&follow_up_request), ["c1", "c2"]);
}

const MIXED_ROUND: u64 = 1;

fn event_positions(events: &[Value], kind: &str, round: u64) -> Vec<usize> {
    events
        .iter()
        .enumerate()
        .filter(|(_, item)| item["kind"] == kind && item["round"] == round)
        .map(|(position, _)| position)
        .collect()
}

fn assert_round_starts_precede_its_finishes(events: &[Value], round: u64) {
    let start_positions = event_positions(events, "toolCallStarted", round);
    let finish_positions = event_positions(events, "toolCallFinished", round);
    let started_call_ids: Vec<&Value> = start_positions
        .iter()
        .map(|position| &events[*position]["callId"])
        .collect();
    assert_eq!(started_call_ids, [&json!("c1"), &json!("c2")]);
    assert!(every_start_announces_two_calls(events, &start_positions));
    assert!(start_positions.last().unwrap() < finish_positions.first().unwrap());
    assert_eq!(finish_positions.len(), start_positions.len());
}

const MIXED_ROUND_CALL_COUNT: u64 = 2;

fn every_start_announces_two_calls(events: &[Value], start_positions: &[usize]) -> bool {
    start_positions
        .iter()
        .all(|position| events[*position]["callsInRound"] == MIXED_ROUND_CALL_COUNT)
}

fn tool_result_call_ids(request: &Value) -> Vec<String> {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["tool_call_id"].as_str())
        .filter(|call_id| !is_synthetic_call_id(call_id))
        .map(str::to_owned)
        .collect()
}

const SYNTHETIC_CALL_ID_PREFIXES: [&str; 2] = ["call-list-tools", "call-current-context"];

fn is_synthetic_call_id(call_id: &str) -> bool {
    SYNTHETIC_CALL_ID_PREFIXES
        .iter()
        .any(|prefix| call_id.starts_with(prefix))
}

#[tokio::test]
async fn tool_timeout_drops_pending_lookup_emits_failed_row_and_continues() {
    const TOOL_TIMEOUT: chrono::Duration = chrono::Duration::milliseconds(25);
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            sse_response(&sse_tool_calls(
                None,
                vec![("c1", "lookup_fake", "{\"key\":\"slow\"}")],
            )),
            sse_response(&sse_text("Timed out gracefully.")),
        ],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let lookup = Arc::new(PendingLookup::default());
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::pending(&lookup)));
    let limits = HarnessLimits {
        per_tool_timeout: TOOL_TIMEOUT.to_std().unwrap(),
        ..HarnessLimits::default()
    };

    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: "Slow tool",
                open_thread_id: None,
            },
            thinking_override: None,
        },
        HarnessConfig {
            registry: registry,
            limits: limits,
        },
    )
    .await
    .unwrap();

    let events = wait_for_done(&fixture.events, 1).await;
    assert!(lookup.dropped.load(Ordering::SeqCst));
    let timed_out = events
        .iter()
        .find(|item| item["kind"] == "toolCallFinished" && item["callId"] == "c1")
        .unwrap();
    assert_eq!(timed_out["outcome"], "failed");
    assert!(timed_out["error"].as_str().unwrap().contains("timed out"));
    assert_eq!(events.last().unwrap()["outcome"], "complete");
}

#[tokio::test]
async fn thinking_on_emits_single_no_thinking_returned_event_only_for_round_one() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            sse_response(&sse_tool_calls(
                None,
                vec![("c1", "lookup_fake", "{\"key\":\"quiet\"}")],
            )),
            sse_response(&sse_text("Quiet answer [1].")),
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
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::fast(Arc::new(AtomicUsize::new(0)))));

    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: "No reasoning model",
                open_thread_id: None,
            },
            thinking_override: None,
        },
        HarnessConfig {
            registry: registry,
            limits: HarnessLimits::default(),
        },
    )
    .await
    .unwrap();

    let events = wait_for_done(&fixture.events, 1).await;
    let thinking_finished: Vec<&Value> = events
        .iter()
        .filter(|item| item["kind"] == "thinkingFinished")
        .collect();
    assert_eq!(thinking_finished.len(), 1);
    assert_eq!(thinking_finished[0]["round"], 1);
    assert_eq!(thinking_finished[0]["returned"], false);
}

#[tokio::test]
async fn stop_cancels_mid_tool_dropping_the_pending_lookup_without_emitting_sources() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![sse_response(&sse_tool_calls(
            None,
            vec![("c1", "lookup_fake", "{\"key\":\"blocked\"}")],
        ))],
    )
    .await;

    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let lookup = Arc::new(PendingLookup::default());
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeLookupTool::pending(&lookup)));

    let request_id = start_cancel_run(&fixture, &registry, "Cancel mid tool").await;
    wait_for_event_match(&fixture.events, "toolCallStarted", "c1").await;
    let start_limit = chrono::Duration::seconds(1).to_std().unwrap();
    tokio::time::timeout(start_limit, lookup.started.notified())
        .await
        .unwrap();
    assert!(fixture.service.session().cancel(&request_id).unwrap());

    let after_tool_cancel = wait_for_done(&fixture.events, 1).await;
    assert!(lookup.dropped.load(Ordering::SeqCst));
    assert_eq!(after_tool_cancel.last().unwrap()["outcome"], "stopped");
    assert!(!after_tool_cancel.iter().any(|item| item["kind"] == "sources"));
}

const PARTIAL_ANSWER: &str = "The November bill was";

fn streamed_text(events: &[Value]) -> String {
    events
        .iter()
        .filter(|item| item["kind"] == "textDelta")
        .filter_map(|item| item["text"].as_str())
        .collect()
}

#[tokio::test]
async fn stop_mid_stream_keeps_the_partial_text_in_events_and_transcript_without_sources() {
    let base_url = start_held_stream_server(PARTIAL_ANSWER).await;
    let fixture = build_fixture(&base_url).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();

    let request_id = start_cancel_run(&fixture, &registry, "Cancel mid stream").await;
    wait_for_event_kind(&fixture.events, "textDelta").await;
    assert!(fixture.service.session().cancel(&request_id).unwrap());

    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(streamed_text(&events), PARTIAL_ANSWER);
    assert!(context_readings(&events).is_empty());
    assert_eq!(events.last().unwrap()["outcome"], "stopped");
    assert_eq!(events.last().unwrap()["finalRound"], 1);
    assert!(!events.iter().any(|item| item["kind"] == "sources"));
    let snapshot = fixture.service.session().snapshot().unwrap();
    let stopped_exchange = snapshot.transcript.current_exchange().unwrap();
    assert_eq!(stopped_exchange.question, "Cancel mid stream");
    assert_eq!(
        stopped_exchange.turns,
        vec![TranscriptTurn::AssistantText {
            text: PARTIAL_ANSWER.to_owned(),
        }]
    );
}

fn supersede_with_committed_successor(service: &AiService, cancelled_request: &str) -> Transcript {
    let registry = service.session();
    assert!(registry.cancel(cancelled_request).unwrap());
    let successor = registry
        .begin(SessionBeginRequest {
            account_id: "acc-1",
            session_id: "sess-1",
            question: "Successor question",
            open_thread_id: None,
        })
        .unwrap();
    let mut successor_transcript = successor.conversation.transcript.clone();
    successor_transcript.push_exchange(crate::support::question_only(successor.question.clone()));
    successor_transcript.push_turn(TranscriptTurn::AssistantText {
        text: "Successor answer".to_owned(),
    });
    let committed = registry
        .commit_conversation(ConversationCommit {
            request_id: successor.request_id.clone(),
            transcript: successor_transcript.clone(),
            pinned_catalogue: successor.conversation.pinned_catalogue.clone(),
            summary: None,
            system_prompt: "SYSTEM".into(),
        })
        .unwrap();
    assert!(committed);
    assert!(registry.retire(&successor.request_id).unwrap());
    successor_transcript
}

#[tokio::test]
async fn a_cancelled_runner_cannot_overwrite_the_conversation_its_successor_committed() {
    let base_url = start_held_stream_server(PARTIAL_ANSWER).await;
    let fixture = build_fixture(&base_url).await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();

    let cancelled_request = start_cancel_run(&fixture, &registry, "Superseded question").await;
    wait_for_event_kind(&fixture.events, "textDelta").await;
    let successor_transcript =
        supersede_with_committed_successor(&fixture.service, &cancelled_request);

    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(events.last().unwrap()["requestId"], cancelled_request);
    assert_eq!(events.last().unwrap()["outcome"], "stopped");
    let snapshot = fixture.service.session().snapshot().unwrap();
    assert_eq!(snapshot.transcript, successor_transcript);
    assert!(!snapshot.has_active);
}

async fn start_cancel_run(
    fixture: &LoopFixture,
    registry: &ToolRegistry<tauri::test::MockRuntime>,
    question: &str,
) -> String {
    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: question,
                open_thread_id: None,
            },
            thinking_override: None,
        },
        HarnessConfig {
            registry: registry.clone(),
            limits: HarnessLimits::default(),
        },
    )
    .await
    .unwrap()
}

const CHAT_WINDOW: usize = 32_768;

fn context_readings(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|event| event["kind"] == "contextUsage")
        .collect()
}

fn assert_estimates_match_requests(events: &[Value], requests: &[Value]) {
    let readings = context_readings(events);
    assert_eq!(readings.len(), requests.len());
    for (reading, request) in readings.iter().zip(requests) {
        let messages = estimate_tokens(&request["messages"].to_string());
        let tools = request
            .get("tools")
            .map_or(0, |definitions| estimate_tokens(&definitions.to_string()));
        assert_eq!(reading["inputTokens"], messages + tools);
        assert_eq!(reading["contextWindowTokens"], CHAT_WINDOW);
        assert_eq!(reading["estimated"], true);
    }
}

async fn ask_with_override(
    fixture: &LoopFixture,
    thinking_override: Option<ThinkingLevel>,
) -> String {
    commands::start_ai_chat(
        AppServices::new(fixture.app.handle()),
        CommandPayload(StartAiChatPayload {
            account_id: "acc-1".into(),
            session_id: "sess-1".into(),
            question: "Latest bill?".into(),
            open_thread_id: None,
            thinking_override: thinking_override,
        }),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn thinking_override_controls_routing_and_reserve_without_changing_the_default() {
    let server = MockServer::start().await;
    let captured = mount_script(&server, vec![sse_response(&sse_text("Answer")); 3]).await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    ask_with_override(&fixture, Some(ThinkingLevel::High)).await;
    wait_for_done(&fixture.events, 1).await;
    fixture
        .service
        .set_thinking(
            fixture.app.handle(),
            ThinkingUpdate {
                account_id: "acc-1".into(),
                level: ThinkingLevel::Low,
            },
        )
        .await
        .unwrap();
    ask_with_override(&fixture, Some(ThinkingLevel::None)).await;
    wait_for_done(&fixture.events, 2).await;
    ask_with_override(&fixture, None).await;
    wait_for_done(&fixture.events, 3).await;

    let requests = captured.lock().unwrap();
    let expected_levels = [ThinkingLevel::High, ThinkingLevel::None, ThinkingLevel::Low];
    assert_eq!(requests.len(), expected_levels.len());
    for (request, level) in requests.iter().zip(expected_levels) {
        assert_round_carries_thinking_level(request, level);
    }
}

fn assert_round_carries_thinking_level(request: &Value, level: ThinkingLevel) {
    let requested = Thinking {
        level: level,
        budget_tokens: usize::try_from(level.default_budget_tokens()).unwrap(),
    };
    assert_eq!(
        request["max_tokens"],
        reply_reserve_tokens(CHAT_WINDOW, requested)
    );
    assert_eq!(request["reasoning_effort"], level.as_str());
    assert!(request.get("stream_options").is_none());
    if !level.is_on() {
        return;
    }
    assert_eq!(
        request["thinking"]["budget_tokens"],
        effective_thinking(CHAT_WINDOW, requested).budget_tokens
    );
}

#[tokio::test]
async fn usage_only_frame_reports_the_prompt_count_with_chat_identity_before_done() {
    const PROMPT_TOKENS: usize = 1234;
    let server = MockServer::start().await;
    let answer = sse_chunk(json!({"content": "Answer"}), Some("stop"));
    let usage = json!({"choices": [], "usage": {"prompt_tokens": PROMPT_TOKENS}});
    let stream = format!("{answer}data: {usage}\n\ndata: [DONE]\n\n");
    mount_script(&server, vec![sse_response(&stream)]).await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    let request_id = ask_with_override(&fixture, None).await;
    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(events.last().unwrap()["kind"], "done");
    let expected = json!({
        "requestId": request_id,
        "sessionId": "sess-1",
        "accountId": "acc-1",
        "kind": "contextUsage",
        "inputTokens": PROMPT_TOKENS,
        "contextWindowTokens": CHAT_WINDOW,
        "estimated": false,
    });
    assert_eq!(context_readings(&events), [&expected]);
}

#[tokio::test]
async fn malformed_and_zero_usage_leave_the_answer_and_estimate_intact() {
    let server = MockServer::start().await;
    let malformed = json!({"usage": {"prompt_tokens": "bad"}});
    let zero = json!({"usage": {"prompt_tokens": 0}});
    let answer = sse_text("Answer");
    let stream = format!("data: {malformed}\n\ndata: {zero}\n\n{answer}");
    let captured = mount_script(&server, vec![sse_response(&stream)]).await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    ask_with_override(&fixture, None).await;
    let events = wait_for_done(&fixture.events, 1).await;
    assert_eq!(streamed_text(&events), "Answer");
    assert_estimates_match_requests(&events, &captured.lock().unwrap());
}

fn tools_unsupported_response() -> ResponseTemplate {
    ResponseTemplate::new(400)
        .set_body_json(json!({"error": {"message": "This model does not support tool calling"}}))
}

#[tokio::test]
async fn provider_errors_and_start_ai_chat_command_map_outcomes_cleanly() {
    let server = MockServer::start().await;
    mount_script(
        &server,
        vec![
            tools_unsupported_response(),
            tools_unsupported_response(),
            tools_unsupported_response(),
            ResponseTemplate::new(401).set_body_json(json!({"error": {"message": "bad key"}})),
            sse_response(&sse_text("Command succeeded")),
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

    for question in ["Try tools", "Try auth", "Try command"] {
        commands::start_ai_chat(
            AppServices::new(fixture.app.handle()),
            CommandPayload(StartAiChatPayload {
                account_id: "acc-1".into(),
                session_id: "sess-1".into(),
                question: question.into(),
                open_thread_id: Some("thr-cmd".into()),
                thinking_override: None,
            }),
        )
        .await
        .unwrap();
        let expected = match question {
            "Try tools" => 1,
            "Try auth" => 2,
            _ => 3,
        };
        wait_for_done(&fixture.events, expected).await;
    }

    let events = fixture.events.lock().unwrap().clone();
    let dones: Vec<&Value> = events.iter().filter(|item| item["kind"] == "done").collect();
    assert_eq!(dones.len(), 3);
    assert_eq!(context_readings(&events).len(), 1);
    assert_eq!(dones[0]["outcome"], "failed");
    assert_eq!(dones[0]["error"]["kind"], "toolsUnsupported");
    assert_eq!(dones[1]["outcome"], "failed");
    assert_eq!(dones[1]["error"]["kind"], "authentication");
    assert_eq!(dones[2]["outcome"], "complete");
}
