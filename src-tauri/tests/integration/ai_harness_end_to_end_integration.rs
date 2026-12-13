use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use chrono::DateTime;
use latentmail_lib::{
    ai::{
        harness::{self, session::SessionBeginRequest},
        tools::STORAGE_FAILURE_MESSAGE,
        AiService,
    },
    attachments::AttachmentCache,
    auth::AuthService,
    contacts::{self, ContactObservation},
    events::AI_CHAT_EVENT,
    storage::{
        Account, AccountRepository, Attachment, AttachmentRepository, HtmlPresence, Label,
        LabelMembershipChange, LabelRepository, Message, MessageKey, MessageRepository, Storage,
        ThreadRepository,
    },
};
use rusqlite::Connection;
use serde_json::{json, Value};
use tauri::{Listener, Manager};
use wiremock::{MockServer, ResponseTemplate};

use super::{
    ai_harness_compaction_integration::{
        configure_16k_account, json_completion_response, mount_script, sse_response, sse_text,
        sse_tool_call, valid_summary, wait_for_done,
    },
    ai_tools_attachment_integration::{mount_attachment, HIDE_ATTACHMENTS_TABLE, SINGLE_PAGE_PDF},
    ai_tools_read_integration::{
        base_variant, day_ts, mount_backfill_gmail_server, mount_gmail_server,
    },
};

const ACCOUNT: &str = "acc-1";
const SESSION: &str = "bill-session";
const THREAD: &str = "northgrid-statements";
const SUPPLIER: &str = "Northgrid Energy <billing@northgrid.co.uk>";
const PDF_ID: &str = "nov-pdf";
const BILL_QUESTION: &str = "How much was my last electricity bill, and did it go up?";
const BILL_ANSWER: &str = "Up from 93.65 GBP [2] to 112.40 GBP [1].";
const SEARCH: &str = "from:billing@northgrid.co.uk label:Receipts";

fn november() -> Message {
    Message {
        sender: SUPPLIER.into(),
        sent_at: day_ts(2026, 12, 3),
        plain_body: Some("See the attached November statement.".into()),
        html_presence: HtmlPresence::Absent,
        has_attachments: true,
        ..base_variant("msg-att", THREAD, "November electricity bill")
    }
}

fn october() -> Message {
    Message {
        sender: SUPPLIER.into(),
        sent_at: day_ts(2026, 11, 4),
        plain_body: Some("October total 93.65 GBP".into()),
        html_presence: HtmlPresence::Absent,
        ..base_variant("bill-oct", THREAD, "October electricity bill")
    }
}

fn backfill() -> Message {
    Message {
        sender: SUPPLIER.into(),
        truncated_body: Some("Partial contract".into()),
        html_presence: HtmlPresence::NeverFetched,
        ..base_variant("m-backfill", "t-3", "Supply contract")
    }
}

fn seed_bill(connection: &Connection, message: Message) {
    MessageRepository::write_full_state(connection, &message).unwrap();
    let key = MessageKey {
        account_id: ACCOUNT,
        message_id: &message.id,
    };
    for label_id in ["INBOX", "bills"] {
        MessageRepository::set_label_membership(
            connection,
            key,
            LabelMembershipChange {
                label_id: label_id,
                present: true,
            },
        )
        .unwrap();
    }
}

fn seed_account(transaction: &Connection) {
    let created = day_ts(2026, 1, 1);
    AccountRepository::upsert(
        transaction,
        &Account {
            id: ACCOUNT.into(),
            email: "me@example.com".into(),
            display_name: "Me".into(),
            avatar_url: None,
            history_id: None,
            needs_reauthentication: false,
            created_at: created,
            updated_at: created,
        },
    )
    .unwrap();
    for (id, name, kind) in [("INBOX", "Inbox", "system"), ("bills", "Receipts", "user")] {
        LabelRepository::upsert(
            transaction,
            &Label {
                account_id: ACCOUNT.into(),
                id: id.into(),
                name: name.into(),
                kind: kind.into(),
                color: None,
                message_count: 2,
            },
        )
        .unwrap();
    }
}

fn seed_mailbox(connection: &mut Connection) {
    let transaction = connection.transaction().unwrap();
    seed_account(&transaction);
    let newest = november();
    contacts::observe(
        &transaction,
        ContactObservation {
            account_id: ACCOUNT,
            mailbox: SUPPLIER,
            seen_at: newest.sent_at,
        },
    )
    .unwrap();
    seed_bill(&transaction, october());
    seed_bill(&transaction, newest.clone());
    let attachment = Attachment {
        attachment_id: PDF_ID.into(),
        filename: "bill.pdf".into(),
        mime_type: "application/pdf".into(),
        size: SINGLE_PAGE_PDF.len().try_into().unwrap(),
        position: 0,
    };
    let key = MessageKey {
        account_id: ACCOUNT,
        message_id: &newest.id,
    };
    AttachmentRepository::replace_for_message(&transaction, key, &[attachment]).unwrap();
    ThreadRepository::recompute(&transaction, ACCOUNT, THREAD).unwrap();
    let contract = backfill();
    MessageRepository::write_full_state(&transaction, &contract).unwrap();
    ThreadRepository::recompute(&transaction, ACCOUNT, &contract.thread_id).unwrap();
    transaction.commit().unwrap();
}

type Recorded = Arc<Mutex<Vec<Value>>>;

struct Mailbox {
    app: tauri::App<tauri::test::MockRuntime>,
    service: AiService,
    events: Recorded,
    requests: Recorded,
    _server: MockServer,
    _database: Connection,
    _cache: tempfile::TempDir,
}

impl Mailbox {
    async fn new(script: Vec<ResponseTemplate>) -> Self {
        let server = MockServer::start().await;
        let requests = mount_script(&server, script).await;
        let uri = format!(
            "file:mail-{}?mode=memory&cache=shared",
            server.address().port()
        );
        let database = Connection::open(&uri).unwrap();
        let storage = Storage::open(uri).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let cache = AttachmentCache::new(directory.path().join("attachments")).unwrap();
        seed_mailbox(&mut storage.connection().unwrap());
        let app = crate::support::app();
        let service = AiService::new(storage.clone());
        app.manage(AuthService::new(storage.clone()));
        app.manage(crate::support::sync_engine(&storage));
        app.manage(storage);
        app.manage(cache);
        app.manage(service.clone());
        configure_16k_account(&app, &service, &format!("{}/v1", server.uri())).await;
        let events = Recorded::default();
        let sink = Arc::clone(&events);
        app.listen(AI_CHAT_EVENT, move |event| {
            let payload = serde_json::from_str(event.payload()).unwrap();
            sink.lock().unwrap().push(payload);
        });
        Self {
            app: app,
            service: service,
            events: events,
            requests: requests,
            _server: server,
            _database: database,
            _cache: directory,
        }
    }

    async fn ask(&self, question: &str) -> Vec<Value> {
        self.events.lock().unwrap().clear();
        let request = SessionBeginRequest {
            account_id: ACCOUNT,
            session_id: SESSION,
            question: question,
            open_thread_id: Some(THREAD),
        };
        let id = harness::start(harness::StartRunInput {
            app: self.app.handle().clone(),
            service: &self.service,
            request: request,
            thinking_override: None,
        })
        .await
        .unwrap();
        let events = wait_for_done(&self.events, 1).await;
        for event in &events {
            assert_eq!(event["requestId"], id);
            assert_eq!(event["accountId"], ACCOUNT);
            assert_eq!(event["sessionId"], SESSION);
        }
        events
    }
}

fn source(reference: usize, message: Message) -> Value {
    let sent = DateTime::from_timestamp(message.sent_at, 0).unwrap();
    json!({
        "reference": reference,
        "senderName": "Northgrid Energy",
        "senderAddress": "billing@northgrid.co.uk",
        "subject": message.subject,
        "sentAtMillis": sent.timestamp_millis(),
        "messageId": message.id,
        "threadId": message.thread_id
    })
}

struct TerminalEvents<'a> {
    events: &'a [Value],
    round: usize,
}

fn assert_answer(terminal: TerminalEvents<'_>, answer: &str, sources: Vec<Value>) {
    let TerminalEvents { events, round } = terminal;
    let [waiting, text, reading, cards, done]: &[Value; 5] = events
        .try_into()
        .expect("Expected model wait, text, context usage, sources and done");
    assert_model_wait(waiting, round);
    assert_eq!(reading["kind"], "contextUsage");
    assert_eq!(text["kind"], "textDelta");
    assert_eq!(text["round"], round);
    assert_eq!(text["text"], answer);
    assert_eq!(cards["kind"], "sources");
    assert_eq!(cards["sources"], json!(sources));
    assert_eq!(done["kind"], "done");
    assert_eq!(done["outcome"], "complete");
    assert_eq!(done["finalRound"], round);
    assert_eq!(done["error"], Value::Null);
}

fn assert_model_wait(event: &Value, round: usize) {
    assert_eq!(event["kind"], "modelWaiting");
    assert_eq!(event["round"], round);
    assert_eq!(event["phase"], "model");
}

fn assert_calls<'a>(events: &'a [Value], tools: &[&str]) -> TerminalEvents<'a> {
    assert_eq!(events[0]["kind"], "started");
    let mut remaining = &events[1..];
    let mut ids = HashSet::new();
    for (round, tool) in tools.iter().enumerate() {
        if round > 0 {
            assert_model_wait(&remaining[0], round);
            assert_eq!(remaining[1]["kind"], "contextUsage");
            remaining = &remaining[2..];
        }
        let (pair, rest) = remaining
            .split_first_chunk::<2>()
            .expect("Missing tool events");
        let [started, finished] = pair;
        assert_eq!(started["kind"], "toolCallStarted");
        assert_eq!(started["tool"], *tool);
        assert_eq!(started["round"], round);
        assert!(
            ids.insert(started["callId"].as_str().unwrap()),
            "Duplicate call ID: {started}"
        );
        assert_eq!(finished["kind"], "toolCallFinished");
        assert_eq!(finished["callId"], started["callId"]);
        assert_eq!(finished["round"], round);
        assert_eq!(finished["outcome"], "done", "{finished}");
        remaining = rest;
    }
    TerminalEvents {
        events: remaining,
        round: tools.len(),
    }
}

fn assert_result(request: &Value, tool: &str, expected: &str) {
    let messages = request["messages"].as_array().unwrap();
    let [assistant, result] = messages.last_chunk::<2>().expect("Missing tool result");
    let call = &assistant["tool_calls"][0];
    assert_eq!(assistant["role"], "assistant");
    assert_eq!(call["function"]["name"], tool);
    assert_eq!(result["role"], "tool");
    assert_eq!(result["tool_call_id"], call["id"]);
    assert!(
        result["content"].as_str().unwrap().contains(expected),
        "{result}"
    );
}

fn answer(text: &str) -> ResponseTemplate {
    sse_response(&sse_text(text))
}

fn native(id: &str, name: &str, arguments: Value) -> ResponseTemplate {
    sse_response(&sse_tool_call(id, name, &arguments.to_string()))
}

fn tagged(_id: &str, name: &str, arguments: Value) -> ResponseTemplate {
    let call = json!({"name":name, "arguments":arguments});
    answer(&format!("<tool_call>{call}</tool_call>"))
}

async fn compare_bills(call: fn(&str, &str, Value) -> ResponseTemplate) {
    let gmail = mount_gmail_server().await;
    mount_attachment(&gmail, PDF_ID, SINGLE_PAGE_PDF).await;
    let mailbox = Mailbox::new(vec![
        call("supplier", "lookup_contacts", json!({"name":"Northgrid"})),
        call("bills", "search_messages", json!({"query": SEARCH})),
        call("latest", "read_message", json!({"ref":1})),
        call("prior", "read_message", json!({"ref":2})),
        call(
            "statement",
            "read_attachment",
            json!({"ref":1,"attachment":1}),
        ),
        answer(BILL_ANSWER),
    ])
    .await;
    let events = mailbox.ask(BILL_QUESTION).await;
    let tools = [
        "list_tools",
        "lookup_contacts",
        "search_messages",
        "read_message",
        "read_message",
        "read_attachment",
    ];
    let terminal = assert_calls(&events, &tools);
    assert_answer(
        terminal,
        BILL_ANSWER,
        vec![source(1, november()), source(2, october())],
    );
    gmail.verify().await;
    let search_result = events
        .iter()
        .find(|event| event["kind"] == "toolCallFinished" && event["round"] == 2)
        .expect("Missing search result");
    assert_eq!(search_result["references"], json!([1, 2]));
    let requests = mailbox.requests.lock().unwrap();
    assert_eq!(requests.len(), tools.len());
    assert_result(&requests[1], "lookup_contacts", "billing@northgrid.co.uk");
    assert_result(&requests[2], "search_messages", "November electricity bill");
    assert_result(&requests[3], "read_message", "1. bill.pdf");
    assert_result(&requests[4], "read_message", "October total 93.65 GBP");
    assert_result(
        &requests[5],
        "read_attachment",
        "Northgrid electricity bill total 112.40 GBP",
    );
}

#[tokio::test]
async fn native_model_compares_bills_using_the_pdf() {
    compare_bills(native).await;
}

#[tokio::test]
async fn text_model_replays_tagged_calls_as_native_calls_without_visible_tags() {
    compare_bills(tagged).await;
}

#[tokio::test]
async fn summarises_the_open_thread_oldest_first() {
    let summary = "October [1] and November [2] statements.";
    let mailbox = Mailbox::new(vec![
        native("view", "current_view", json!({})),
        native("thread", "read_thread", json!({"ref":1})),
        answer(summary),
    ])
    .await;
    let events = mailbox.ask("Summarise this thread").await;
    let terminal = assert_calls(&events, &["list_tools", "current_view", "read_thread"]);
    assert_answer(
        terminal,
        summary,
        vec![source(1, october()), source(2, november())],
    );
    let requests = mailbox.requests.lock().unwrap();
    assert_result(&requests[1], "current_view", "Messages (2)");
    assert_result(&requests[2], "read_thread", "October total 93.65 GBP");
    assert_result(
        &requests[2],
        "read_thread",
        "See the attached November statement.",
    );
}

#[tokio::test]
async fn fresh_account_can_search_without_semantic_tools() {
    let reply = "November bill [1].";
    let mailbox = Mailbox::new(vec![
        native(
            "search",
            "search_messages",
            json!({"query":"has:attachment"}),
        ),
        answer(reply),
    ])
    .await;
    let events = mailbox.ask("Find an attached bill").await;
    let terminal = assert_calls(&events, &["list_tools", "search_messages"]);
    assert_answer(terminal, reply, vec![source(1, november())]);
    assert_eq!(events[2]["count"], 9);
    assert!(!events[2]["catalogue"]["toolNames"]
        .to_string()
        .contains("semantic_search"));
    for request in mailbox.requests.lock().unwrap().iter() {
        assert_eq!(request["tools"].as_array().unwrap().len(), 10);
        assert!(!request["tools"].to_string().contains("semantic_search"));
        assert!(!request["messages"][3]["content"]
            .as_str()
            .unwrap()
            .contains("semantic_search"));
    }
}

#[tokio::test]
async fn follow_up_cites_the_original_message_after_summarising_earlier_exchanges() {
    let first = "November [1].";
    let follow_up = "Northgrid Energy [1].";
    let mailbox = Mailbox::new(vec![
        native("search", "search_messages", json!({"query": SEARCH})),
        answer(first),
        ResponseTemplate::new(400).set_body_string("maximum context length exceeded"),
        json_completion_response(&valid_summary("Northgrid November bill [1]")),
        answer(follow_up),
    ])
    .await;
    let events = mailbox.ask("Find my latest bill").await;
    let terminal = assert_calls(&events, &["list_tools", "search_messages"]);
    assert_answer(terminal, first, vec![source(1, november())]);
    let events = mailbox.ask("Who sent it?").await;
    assert_eq!(events[0]["kind"], "started");
    assert_model_wait(&events[1], 1);
    assert_eq!(events[2]["kind"], "compactionStarted");
    assert_eq!(events[2]["scope"], "earlierQuestions");
    assert_eq!(events[3]["kind"], "compactionFinished");
    assert_eq!(events[3]["partId"], events[2]["partId"]);
    assert_eq!(events[3]["mode"], "summarised");
    assert_answer(
        TerminalEvents {
            events: &events[4..],
            round: 1,
        },
        follow_up,
        vec![source(1, november())],
    );
    let requests = mailbox.requests.lock().unwrap();
    let retry = &requests[4]["messages"];
    assert!(retry[0]["content"]
        .as_str()
        .unwrap()
        .contains("Northgrid November bill [1]"));
    assert_eq!(retry[1]["content"], "Who sent it?");
    assert_eq!(retry[3], requests[0]["messages"][3]);
}

#[tokio::test]
async fn unsupported_tools_fail_without_sources_after_the_reasoning_ladder() {
    const TIERS: usize = 4;
    let rejected = ResponseTemplate::new(400).set_body_string("Tool calling is not supported");
    let mailbox = Mailbox::new(vec![rejected; TIERS]).await;
    let events = mailbox.ask(BILL_QUESTION).await;
    let terminal = assert_calls(&events, &["list_tools"]).events;
    let [waiting, done]: &[Value; 2] = terminal.try_into().unwrap();
    assert_model_wait(waiting, 1);
    assert_eq!(done["kind"], "done");
    assert_eq!(done["outcome"], "failed");
    assert_eq!(done["finalRound"], 1);
    assert_eq!(done["error"], json!({"kind":"toolsUnsupported"}));
    assert_eq!(mailbox.requests.lock().unwrap().len(), TIERS);
}

#[tokio::test]
async fn backfill_only_message_fetches_the_full_gmail_body() {
    let gmail = mount_backfill_gmail_server().await;
    let reply = "Full downloaded contract text from Gmail. [1]";
    let mailbox = Mailbox::new(vec![
        native(
            "search",
            "search_messages",
            json!({"query":"subject:contract"}),
        ),
        native("contract", "read_message", json!({"ref":1})),
        answer(reply),
    ])
    .await;
    let events = mailbox.ask("Read my supply contract").await;
    let terminal = assert_calls(&events, &["list_tools", "search_messages", "read_message"]);
    assert_answer(terminal, reply, vec![source(1, backfill())]);
    gmail.verify().await;
    let requests = mailbox.requests.lock().unwrap();
    assert_result(
        &requests[2],
        "read_message",
        "Full downloaded contract text from Gmail.",
    );
}

fn is_finished_row_of(event: &Value, call_id: &str) -> bool {
    let is_finished = event["kind"] == "toolCallFinished";
    is_finished && event["callId"] == call_id
}

#[tokio::test]
async fn a_storage_failure_reaches_the_transcript_and_the_model_only_as_approved_text() {
    let reply = "I could not open the attachment.";
    let mailbox = Mailbox::new(vec![
        native("view", "current_view", json!({})),
        native(
            "statement",
            "read_attachment",
            json!({"ref":2,"attachment":1}),
        ),
        answer(reply),
    ])
    .await;
    mailbox
        ._database
        .execute_batch(HIDE_ATTACHMENTS_TABLE)
        .unwrap();
    let events = mailbox.ask("What does the November statement say?").await;
    let internal_detail = "no such table";
    let finished = events
        .iter()
        .find(|event| is_finished_row_of(event, "statement"))
        .expect("Missing read_attachment row");
    assert_eq!(finished["outcome"], "failed");
    assert_eq!(finished["error"], STORAGE_FAILURE_MESSAGE);
    let emitted = Value::Array(events.clone()).to_string();
    assert!(!emitted.contains(internal_detail));
    let requests = mailbox.requests.lock().unwrap();
    assert_result(&requests[2], "read_attachment", STORAGE_FAILURE_MESSAGE);
    assert!(!requests[2].to_string().contains(internal_detail));
}
