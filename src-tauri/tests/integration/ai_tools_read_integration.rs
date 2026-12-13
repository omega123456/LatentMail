use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{TimeZone, Utc};
use latentmail_lib::{
    ai::{
        harness::{
            budget::{fixed_overhead_tokens, per_tool_result_char_cap, DEFAULT_ROUND_LIMIT},
            prompt::{render_system_prompt, render_tool_reference, SystemPromptInput},
            references::{MessageIdentity, ReferenceStore},
        },
        provider::Thinking,
        tools::{
            current_view::CURRENT_VIEW_NAME,
            execute_safely,
            read_message::READ_MESSAGE_NAME,
            read_thread::{READ_THREAD_NAME, READ_THREAD_PAGE_SIZE},
            Tool, ToolContext, ToolOutcomeStatus, ToolRegistry, BODY_DOWNLOAD_FAILURE_MESSAGE,
        },
        AiService,
    },
    auth::AuthService,
    storage::{
        Account, AccountRepository, Attachment, AttachmentRepository, HtmlPresence, Label,
        LabelMembershipChange, LabelRepository, Message, MessageKey, MessageRepository,
        RecipientRolesUpdate, Storage, ThinkingLevel, ThreadRepository,
        MEDIUM_THINKING_BUDGET_TOKENS, MIN_CONTEXT_WINDOW_TOKENS,
    },
};
use tauri::Manager;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

pub(super) fn day_ts(year: i32, month: u32, day: u32) -> i64 {
    Utc.with_ymd_and_hms(year, month, day, 14, 0, 0)
        .single()
        .unwrap()
        .timestamp()
}

fn build_context(
    open_thread_id: Option<String>,
    result_char_cap: usize,
) -> (
    tempfile::TempDir,
    tauri::App<tauri::test::MockRuntime>,
    ToolContext<tauri::test::MockRuntime>,
) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    let connection = storage.connection().unwrap();
    AccountRepository::upsert(
        &connection,
        &Account {
            id: "acc-1".into(),
            email: "me@example.com".into(),
            display_name: "Me".into(),
            avatar_url: None,
            history_id: None,
            needs_reauthentication: false,
            created_at: day_ts(2026, 1, 1),
            updated_at: day_ts(2026, 1, 1),
        },
    )
    .unwrap();
    LabelRepository::upsert(
        &connection,
        &Label {
            account_id: "acc-1".into(),
            id: "INBOX".into(),
            name: "Inbox".into(),
            kind: "system".into(),
            color: None,
            message_count: 0,
        },
    )
    .unwrap();
    drop(connection);

    let app = crate::support::app();
    let sync = crate::support::sync_engine(&storage);
    app.manage(AuthService::new(storage.clone()));
    app.manage(sync);
    app.manage(storage.clone());

    let service = AiService::new(storage.clone());
    let context = ToolContext {
        app: app.handle().clone(),
        storage: storage,
        service: service,
        account_id: "acc-1".into(),
        account_email: "me@example.com".into(),
        open_thread_id: open_thread_id,
        references: ReferenceStore::new(),
        result_char_cap: result_char_cap,
        pdf_timeout: Duration::from_secs(15),
        semantic_available: false,
        available_tools: Vec::new(),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    (directory, app, context)
}

fn assign_ref(context: &ToolContext<tauri::test::MockRuntime>, message: &Message) -> usize {
    context
        .references
        .assign(MessageIdentity {
            message_id: message.id.clone(),
            thread_id: message.thread_id.clone(),
            sender: message.sender.clone(),
            subject: message.subject.clone(),
            sent_at: message.sent_at,
        })
        .unwrap()
        .reference
}

async fn run_tool(
    tool: &Arc<dyn Tool<tauri::test::MockRuntime>>,
    context: &ToolContext<tauri::test::MockRuntime>,
    args: &str,
) -> latentmail_lib::ai::tools::ToolOutcome {
    let parsed = tool.parse(args).unwrap();
    execute_safely(Arc::clone(tool), context.clone(), parsed).await
}

fn seed_open_thread(storage: &Storage) {
    let connection = storage.connection().unwrap();
    for (id, sender, day) in [
        ("m1", "Alice <alice@example.com>", 1),
        ("m2", "Bob <bob@example.com>", 2),
    ] {
        MessageRepository::write_full_state(
            &connection,
            &Message {
                account_id: "acc-1".into(),
                id: id.into(),
                thread_id: "thr-open".into(),
                rfc_message_id: None,
                sender: sender.into(),
                recipients: "me@example.com".into(),
                subject: "Quarterly budget".into(),
                sent_at: day_ts(2026, 6, day),
                snippet: "Budget note".into(),
                html_body: None,
                plain_body: Some("Budget body".into()),
                has_attachments: false,
                is_unread: false,
                is_starred: false,
                history_id: 1,
                truncated_body: None,
                html_presence: HtmlPresence::Absent,
            },
        )
        .unwrap();
    }
    ThreadRepository::recompute(&connection, "acc-1", "thr-open").unwrap();
}

#[tokio::test]
async fn current_view_reports_open_thread_or_states_nothing_is_open() {
    let (_dir, _app, context_closed) = build_context(None, 12_000);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(CURRENT_VIEW_NAME).unwrap();

    assert!(tool.parse(r#"{"bad":1}"#).is_err());
    let input = tool.parse("{}").unwrap();
    assert!(tool.display_target(&input, &context_closed).is_none());

    let closed = execute_safely(Arc::clone(&tool), context_closed, input.clone()).await;
    assert_eq!(closed.status, ToolOutcomeStatus::Done);
    assert_eq!(closed.display.count, Some(0));
    assert!(closed.content.contains("No email or conversation is currently open"));

    let (_dir2, _app2, context_open) = build_context(Some("thr-open".into()), 12_000);
    seed_open_thread(&context_open.storage);

    assert_eq!(
        tool.display_target(&input, &context_open).as_deref(),
        Some("Quarterly budget")
    );
    let open = execute_safely(tool, context_open, input).await;
    assert_eq!(open.status, ToolOutcomeStatus::Done);
    assert_eq!(open.display.target.as_deref(), Some("Quarterly budget"));
    assert_eq!(open.display.count, Some(2));
    assert_eq!(open.display.references.newly_assigned, vec![1, 2]);
    assert_eq!(open.display.references.shown, vec![1, 2]);
    assert!(open.content.contains("Subject: Quarterly budget"));
    assert!(open.content.contains("[1]"));
    assert!(open.content.contains("[2]"));
}

struct ReadFixtureRefs {
    plain: usize,
    html: usize,
    backfill: usize,
    oversize: usize,
}

pub(super) fn base_variant(id: &str, thread_id: &str, subject: &str) -> Message {
    Message {
        account_id: "acc-1".into(),
        id: id.into(),
        thread_id: thread_id.into(),
        rfc_message_id: None,
        sender: "sender@example.com".into(),
        recipients: "me@example.com".into(),
        subject: subject.into(),
        sent_at: day_ts(2026, 11, 3),
        snippet: "Snippet".into(),
        html_body: None,
        plain_body: None,
        has_attachments: false,
        is_unread: false,
        is_starred: false,
        history_id: 1,
        truncated_body: None,
        html_presence: HtmlPresence::Present,
    }
}

fn build_read_variants() -> [Message; 4] {
    let plain = Message {
        sender: "Northgrid <billing@northgrid.co.uk>".into(),
        html_body: Some("<p>HTML version</p>".into()),
        plain_body: Some(format!("Amount due: 112.40 GBP. {}", "Details line. ".repeat(60))),
        has_attachments: true,
        ..base_variant("m-plain", "t-1", "November electricity bill")
    };
    let html = Message {
        sender: "Design <design@example.com>".into(),
        sent_at: day_ts(2026, 11, 4),
        html_body: Some("<h1>Launch Plan</h1><p>Ships on <b>Friday</b>.</p>".into()),
        ..base_variant("m-html", "t-2", "HTML only update")
    };
    let backfill = Message {
        sender: "Archive <archive@example.com>".into(),
        sent_at: day_ts(2026, 11, 5),
        truncated_body: Some("Truncated backfill excerpt".into()),
        html_presence: HtmlPresence::NeverFetched,
        ..base_variant("m-backfill", "t-3", "Backfilled contract")
    };
    let oversize = Message {
        sender: "Big <big@example.com>".into(),
        sent_at: day_ts(2026, 11, 6),
        truncated_body: Some("Stored oversize excerpt".into()),
        html_presence: HtmlPresence::TooLarge,
        ..base_variant("m-oversize", "t-4", "Huge report")
    };
    [plain, html, backfill, oversize]
}

fn seed_read_fixture(context: &ToolContext<tauri::test::MockRuntime>) -> ReadFixtureRefs {
    let variants = build_read_variants();
    let connection = context.storage.connection().unwrap();
    for msg in &variants {
        MessageRepository::write_full_state(&connection, msg).unwrap();
    }
    let key = MessageKey {
        account_id: "acc-1",
        message_id: "m-plain",
    };
    MessageRepository::set_recipient_roles(
        &connection,
        key,
        RecipientRolesUpdate {
            to: "me@example.com",
            cc: "finance@example.com",
            bcc: "",
            references: None,
        },
    )
    .unwrap();
    MessageRepository::set_label_membership(
        &connection,
        key,
        LabelMembershipChange {
            label_id: "INBOX",
            present: true,
        },
    )
    .unwrap();
    AttachmentRepository::replace_for_message(
        &connection,
        key,
        &[
            Attachment {
                attachment_id: "a1".into(),
                filename: "bill-2026-11.pdf".into(),
                mime_type: "application/pdf".into(),
                size: 14_500,
                position: 0,
            },
            Attachment {
                attachment_id: "a2".into(),
                filename: "notes.txt".into(),
                mime_type: "text/plain".into(),
                size: 120,
                position: 1,
            },
        ],
    )
    .unwrap();
    ReadFixtureRefs {
        plain: assign_ref(context, &variants[0]),
        html: assign_ref(context, &variants[1]),
        backfill: assign_ref(context, &variants[2]),
        oversize: assign_ref(context, &variants[3]),
    }
}

pub(super) async fn mount_gmail_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "tok",
            "token_type": "Bearer",
        })))
        .mount(&server)
        .await;
    crate::support::set_env("LATENTMAIL_GOOGLE_CLIENT_ID", "client");
    crate::support::set_env("LATENTMAIL_GOOGLE_TOKEN_URL", format!("{}/token", server.uri()));
    crate::support::set_env("LATENTMAIL_GMAIL_BASE_URL", server.uri());
    latentmail_lib::auth::save_refresh_token("acc-1", "refresh-token").unwrap();
    server
}

pub(super) async fn mount_backfill_gmail_server() -> MockServer {
    let server = mount_gmail_server().await;
    let full_body_encoded = URL_SAFE_NO_PAD.encode("Full downloaded contract text from Gmail.");
    Mock::given(method("GET"))
        .and(path("/users/me/messages/m-backfill"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "m-backfill",
            "threadId": "t-3",
            "historyId": "2",
            "payload": {
                "mimeType": "text/plain",
                "body": { "data": full_body_encoded }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn read_message_renders_headers_html_fallback_paging_and_triggers_body_fetch_only_when_needed()
{
    let (_dir, _app, context) = build_context(None, 900);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(READ_MESSAGE_NAME).unwrap();

    assert!(tool.parse(r#"{"ref":0}"#).unwrap_err().contains("positive"));
    let unknown = run_tool(&tool, &context, r#"{"ref":99}"#).await;
    assert_eq!(unknown.status, ToolOutcomeStatus::Failed);
    assert!(unknown.content.contains("Unknown email reference [99]"));

    let refs = seed_read_fixture(&context);
    let server = mount_backfill_gmail_server().await;

    let plain_input = tool.parse(&format!(r#"{{"ref":{}}}"#, refs.plain)).unwrap();
    assert_eq!(
        tool.display_target(&plain_input, &context).as_deref(),
        Some("[1] November electricity bill")
    );
    let part1 = execute_safely(Arc::clone(&tool), context.clone(), plain_input).await;
    assert_eq!(part1.status, ToolOutcomeStatus::Done);
    assert!(part1.display.count.is_none());
    assert!(part1.display.references.newly_assigned.is_empty());
    assert_eq!(part1.display.references.shown, vec![refs.plain]);
    assert!(part1.content.contains("Cc: finance@example.com"));
    assert!(part1.content.contains("Labels: Inbox"));
    assert!(part1.content.contains("1. bill-2026-11.pdf (application/pdf, 14.2 KB)"));
    assert!(part1.content.contains("2. notes.txt (text/plain, 120 B)"));
    assert!(part1.content.contains("Amount due: 112.40 GBP."));
    assert!(!part1.content.contains("HTML version"));
    assert!(part1.content.contains("Call read_message with ref 1 and offset"));

    let past_end = run_tool(
        &tool,
        &context,
        &format!(r#"{{"ref":{},"offset":99999}}"#, refs.plain),
    )
    .await;
    assert_eq!(past_end.status, ToolOutcomeStatus::Failed);
    assert!(past_end.content.contains("past the end"));

    let html_outcome = run_tool(&tool, &context, &format!(r#"{{"ref":{}}}"#, refs.html)).await;
    assert!(html_outcome.content.contains("Launch Plan") && !html_outcome.content.contains("<h1>"));

    let backfill_outcome =
        run_tool(&tool, &context, &format!(r#"{{"ref":{}}}"#, refs.backfill)).await;
    assert!(backfill_outcome
        .content
        .contains("Full downloaded contract text from Gmail."));

    let oversize_outcome =
        run_tool(&tool, &context, &format!(r#"{{"ref":{}}}"#, refs.oversize)).await;
    assert!(oversize_outcome.content.contains("Stored oversize excerpt"));
    assert!(oversize_outcome.content.contains("too large"));

    server.verify().await;
}

pub(super) fn minimum_window_result_char_cap() -> usize {
    let system_prompt = render_system_prompt(&SystemPromptInput {
        user_email: "me@example.com",
        round_limit: DEFAULT_ROUND_LIMIT,
    });
    let every_tool = ToolRegistry::<tauri::test::MockRuntime>::default_registry().catalogue(true);
    let fixed_overhead = fixed_overhead_tokens(
        &system_prompt,
        &render_tool_reference(every_tool.semantic_available()),
        &every_tool.definitions(),
    );
    let minimum_window = usize::try_from(MIN_CONTEXT_WINDOW_TOKENS).unwrap();
    let medium_thinking = Thinking {
        level: ThinkingLevel::Medium,
        budget_tokens: usize::try_from(MEDIUM_THINKING_BUDGET_TOKENS).unwrap(),
    };
    per_tool_result_char_cap(minimum_window, medium_thinking, fixed_overhead)
}

fn seed_long_thread(storage: &Storage) -> Message {
    let bodies = (1..=12)
        .map(|index| match index == 1 {
            true => "Long opening message. ".repeat(50),
            false => format!("Short reply #{index}."),
        })
        .collect();
    seed_thread(
        storage,
        ThreadSeed {
            subject: "Roadmap discussion",
            bodies: bodies,
        },
    )
}

struct ThreadSeed<'a> {
    subject: &'a str,
    bodies: Vec<String>,
}

fn seed_thread(storage: &Storage, seed: ThreadSeed<'_>) -> Message {
    let connection = storage.connection().unwrap();
    let mut last_message = None;
    for (position, body) in seed.bodies.into_iter().enumerate() {
        let index = u32::try_from(position + 1).unwrap();
        let msg = Message {
            account_id: "acc-1".into(),
            id: format!("tm-{index:02}"),
            thread_id: "thr-long".into(),
            rfc_message_id: None,
            sender: format!("person{index}@example.com"),
            recipients: "me@example.com".into(),
            subject: seed.subject.into(),
            sent_at: day_ts(2026, 8, index),
            snippet: "Snippet".into(),
            html_body: None,
            plain_body: Some(body),
            has_attachments: false,
            is_unread: false,
            is_starred: false,
            history_id: 1,
            truncated_body: None,
            html_presence: HtmlPresence::Absent,
        };
        MessageRepository::write_full_state(&connection, &msg).unwrap();
        last_message = Some(msg);
    }
    ThreadRepository::recompute(&connection, "acc-1", "thr-long").unwrap();
    last_message.unwrap()
}

#[tokio::test]
async fn read_thread_orders_oldest_first_pages_ten_messages_and_shortens_long_bodies() {
    let (_dir, _app, context) = build_context(None, 2_000);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(READ_THREAD_NAME).unwrap();

    assert!(tool.parse(r#"{"ref":0}"#).is_err());

    let last_message = seed_long_thread(&context.storage);
    let seed_ref = assign_ref(&context, &last_message);
    let page1_input = tool.parse(&format!(r#"{{"ref":{seed_ref}}}"#)).unwrap();
    assert_eq!(
        tool.display_target(&page1_input, &context).as_deref(),
        Some("[1] Roadmap discussion")
    );
    let page1 = execute_safely(Arc::clone(&tool), context.clone(), page1_input).await;
    assert_eq!(page1.status, ToolOutcomeStatus::Done);
    assert_eq!(page1.display.count, Some(12));
    assert_eq!(page1.display.preview.len(), 3);
    assert_eq!(page1.display.more_count, 9);
    assert_eq!(page1.display.references.newly_assigned.len(), 10);
    assert!(page1.content.contains("messages 1-10 of 12, oldest first"));
    assert!(page1.content.contains("Shortened. Call read_message"));
    assert!(page1.content.contains("offset 10"));
    assert!(
        page1.content.find("person1@example.com").unwrap()
            < page1.content.find("person2@example.com").unwrap()
    );

    let page2 = run_tool(&tool, &context, &format!(r#"{{"ref":{seed_ref},"offset":10}}"#)).await;
    assert_eq!(page2.display.references.newly_assigned.len(), 1);
    assert_eq!(page2.display.references.shown.len(), 2);
    assert!(page2.content.contains("messages 11-12 of 12"));
    assert!(page2.content.contains("End of conversation (12 messages)"));

    let past_end = run_tool(&tool, &context, &format!(r#"{{"ref":{seed_ref},"offset":12}}"#)).await;
    assert_eq!(past_end.status, ToolOutcomeStatus::Failed);
    assert!(past_end.content.contains("past the end"));

    let unknown = run_tool(&tool, &context, r#"{"ref":77}"#).await;
    assert_eq!(unknown.status, ToolOutcomeStatus::Failed);
    assert!(unknown.content.contains("Unknown email reference [77]"));
}

const LONG_THREAD_MESSAGES: usize = 12;
const LONG_MESSAGE_BODY_REPEATS: usize = 150;
const LONG_OPEN_THREAD_MESSAGES: usize = 25;
const LONG_SUBJECT_REPEATS: usize = 40;

fn long_message_bodies(count: usize) -> Vec<String> {
    (1..=count)
        .map(|index| {
            format!("Detailed status update number {index}. ").repeat(LONG_MESSAGE_BODY_REPEATS)
        })
        .collect()
}

#[tokio::test]
async fn read_thread_long_pages_keep_every_header_and_the_footer_within_the_minimum_cap() {
    let result_char_cap = minimum_window_result_char_cap();
    let (_dir, _app, context) = build_context(None, result_char_cap);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(READ_THREAD_NAME).unwrap();
    let last_message = seed_thread(
        &context.storage,
        ThreadSeed {
            subject: "Roadmap discussion",
            bodies: long_message_bodies(LONG_THREAD_MESSAGES),
        },
    );
    let seed_ref = assign_ref(&context, &last_message);

    let page1 = run_tool(&tool, &context, &format!(r#"{{"ref":{seed_ref}}}"#)).await;
    assert_eq!(page1.status, ToolOutcomeStatus::Done);
    assert!(page1.content.chars().count() <= result_char_cap);
    for index in 1..=READ_THREAD_PAGE_SIZE {
        let header = format!("| From: person{index}@example.com\nTo: me@example.com");
        assert!(page1.content.contains(&header), "missing header {index}");
    }
    let shortened_count = page1.content.matches("[Shortened. Call read_message").count();
    assert_eq!(shortened_count, READ_THREAD_PAGE_SIZE);
    let continuation = format!(
        "[Showing messages 1-10 of 12. Call read_thread with ref {seed_ref} and offset 10 to continue.]"
    );
    assert!(page1.content.ends_with(&continuation), "{}", page1.content);

    let second_page_args = format!(r#"{{"ref":{seed_ref},"offset":10}}"#);
    let page2 = run_tool(&tool, &context, &second_page_args).await;
    assert!(page2.content.chars().count() <= result_char_cap);
    assert!(page2.content.contains("| From: person11@example.com"));
    assert!(page2.content.contains("| From: person12@example.com"));
    assert!(page2.content.ends_with("[End of conversation (12 messages).]"));
}

#[tokio::test]
async fn current_view_lists_every_message_of_a_long_open_thread_within_the_minimum_cap() {
    let result_char_cap = minimum_window_result_char_cap();
    let (_dir, _app, context) = build_context(Some("thr-long".into()), result_char_cap);
    let long_subject = "Quarterly roadmap ".repeat(LONG_SUBJECT_REPEATS);
    seed_thread(
        &context.storage,
        ThreadSeed {
            subject: &long_subject,
            bodies: long_message_bodies(LONG_OPEN_THREAD_MESSAGES),
        },
    );
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(CURRENT_VIEW_NAME).unwrap();

    let view = run_tool(&tool, &context, "{}").await;
    assert_eq!(view.status, ToolOutcomeStatus::Done);
    assert!(view.content.chars().count() <= result_char_cap);
    assert_eq!(view.display.references.newly_assigned.len(), LONG_OPEN_THREAD_MESSAGES);
    for reference in 1..=LONG_OPEN_THREAD_MESSAGES {
        assert!(view.content.contains(&format!("\n[{reference}] ")), "missing row {reference}");
    }
}

#[tokio::test]
async fn current_view_missing_thread_and_read_message_fetch_failure_degrade_cleanly() {
    let (_dir, _app, context) = build_context(Some("missing-thread".into()), 2_000);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let view_tool = registry.get(CURRENT_VIEW_NAME).unwrap();
    let missing = run_tool(&view_tool, &context, "{}").await;
    assert_eq!(missing.status, ToolOutcomeStatus::Done);
    assert_eq!(missing.display.count, Some(0));

    let with_excerpt = Message {
        truncated_body: Some("Saved excerpt text".into()),
        html_presence: HtmlPresence::NeverFetched,
        ..base_variant("m-fail-excerpt", "t-e", "")
    };
    let without_body = Message {
        sender: String::new(),
        recipients: String::new(),
        truncated_body: None,
        html_presence: HtmlPresence::NeverFetched,
        ..base_variant("m-fail-empty", "t-f", "")
    };
    {
        let connection = context.storage.connection().unwrap();
        MessageRepository::write_full_state(&connection, &with_excerpt).unwrap();
        MessageRepository::write_full_state(&connection, &without_body).unwrap();
    }
    let excerpt_ref = assign_ref(&context, &with_excerpt);
    let empty_ref = assign_ref(&context, &without_body);

    let read_tool = registry.get(READ_MESSAGE_NAME).unwrap();
    let fallback = run_tool(&read_tool, &context, &format!(r#"{{"ref":{excerpt_ref}}}"#)).await;
    assert_eq!(fallback.status, ToolOutcomeStatus::Done);
    assert!(fallback.content.contains("Saved excerpt text"));
    assert!(fallback
        .content
        .contains("\nNote: Could not download full body; showing the stored text.\n"));

    let failed = run_tool(&read_tool, &context, &format!(r#"{{"ref":{empty_ref}}}"#)).await;
    assert_eq!(failed.status, ToolOutcomeStatus::Failed);
    assert_eq!(failed.content, BODY_DOWNLOAD_FAILURE_MESSAGE);
    assert_eq!(failed.display.error.as_deref(), Some(BODY_DOWNLOAD_FAILURE_MESSAGE));
}
