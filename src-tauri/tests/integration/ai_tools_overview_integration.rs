use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

use chrono::{TimeZone, Utc};
use latentmail_lib::{
    ai::{
        harness::references::ReferenceStore,
        tools::{
            current_context::CURRENT_CONTEXT_NAME, execute_safely, list_labels::LIST_LABELS_NAME,
            lookup_contacts::LOOKUP_CONTACTS_NAME, mailbox_overview::MAILBOX_OVERVIEW_NAME,
            ToolContext, ToolDisplay, ToolOutcomeStatus, ToolRegistry,
        },
        AiService,
    },
    contacts::{self, ContactObservation},
    storage::{
        Account, AccountAiConfigRepository, AccountRepository, EmbeddingModelSpec,
        EmbeddingRepository, HtmlPresence, Label, LabelMembershipChange, LabelRepository, Message,
        MessageEmbedding, MessageKey, MessageRepository, Storage, ThreadRepository,
        TraversalCursor, TraversalCursorRepository, TraversalKind,
    },
};

fn day_ts(year: i32, month: u32, day: u32) -> i64 {
    Utc.with_ymd_and_hms(year, month, day, 10, 0, 0)
        .single()
        .unwrap()
        .timestamp()
}

struct SeedMessage<'a> {
    account_id: &'a str,
    id: &'a str,
    thread_id: &'a str,
    sent_at: i64,
    labels: &'a [&'a str],
}

fn build_context() -> (
    tempfile::TempDir,
    tauri::App<tauri::test::MockRuntime>,
    ToolContext<tauri::test::MockRuntime>,
) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    let connection = storage.connection().unwrap();
    for (id, email, name) in [
        ("acc-1", "me@example.com", "Me"),
        ("acc-2", "other@example.com", "Other"),
    ] {
        AccountRepository::upsert(
            &connection,
            &Account {
                id: id.into(),
                email: email.into(),
                display_name: name.into(),
                avatar_url: None,
                history_id: None,
                needs_reauthentication: false,
                created_at: day_ts(2026, 1, 1),
                updated_at: day_ts(2026, 1, 1),
            },
        )
        .unwrap();
    }
    drop(connection);
    let service = AiService::new(storage.clone());
    let app = crate::support::app();
    let context = ToolContext {
        app: app.handle().clone(),
        storage: storage,
        service: service,
        account_id: "acc-1".into(),
        account_email: "me@example.com".into(),
        open_thread_id: None,
        references: ReferenceStore::new(),
        result_char_cap: 12_000,
        pdf_timeout: Duration::from_secs(15),
        semantic_available: false,
        available_tools: Vec::new(),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    (directory, app, context)
}

fn seed_message(connection: &rusqlite::Connection, input: SeedMessage<'_>) {
    let is_unread = input.labels.contains(&"UNREAD");
    MessageRepository::write_full_state(
        connection,
        &Message {
            account_id: input.account_id.into(),
            id: input.id.into(),
            thread_id: input.thread_id.into(),
            rfc_message_id: None,
            sender: "alice@example.com".into(),
            recipients: "me@example.com".into(),
            subject: format!("Subject {}", input.id),
            sent_at: input.sent_at,
            snippet: "Snippet".into(),
            html_body: None,
            plain_body: Some("Body".into()),
            has_attachments: false,
            is_unread: is_unread,
            is_starred: false,
            history_id: 1,
            truncated_body: None,
            html_presence: HtmlPresence::Absent,
        },
    )
    .unwrap();
    for label_id in input.labels {
        MessageRepository::set_label_membership(
            connection,
            MessageKey {
                account_id: input.account_id,
                message_id: input.id,
            },
            LabelMembershipChange {
                label_id: label_id,
                present: true,
            },
        )
        .unwrap();
    }
    ThreadRepository::recompute(connection, input.account_id, input.thread_id).unwrap();
}

fn seed_overview_messages(connection: &rusqlite::Connection) {
    for (id, name) in [("INBOX", "Inbox"), ("UNREAD", "Unread")] {
        for account_id in ["acc-1", "acc-2"] {
            LabelRepository::upsert(
                connection,
                &Label {
                    account_id: account_id.into(),
                    id: id.into(),
                    name: name.into(),
                    kind: "system".into(),
                    color: None,
                    message_count: 0,
                },
            )
            .unwrap();
        }
    }
    let rows = [
        ("acc-1", "m1", "t1", day_ts(2026, 2, 10), &["INBOX", "UNREAD"][..]),
        ("acc-1", "m2", "t1", day_ts(2026, 5, 20), &["INBOX"][..]),
        ("acc-1", "m3", "t2", day_ts(2026, 11, 4), &["INBOX"][..]),
        ("acc-2", "other-1", "other-t", day_ts(2025, 1, 1), &["INBOX", "UNREAD"][..]),
    ];
    for (account_id, id, thread_id, sent_at, labels) in rows {
        seed_message(
            connection,
            SeedMessage {
                account_id: account_id,
                id: id,
                thread_id: thread_id,
                sent_at: sent_at,
                labels: labels,
            },
        );
    }
}

fn seed_overview_index_and_cursor(connection: &rusqlite::Connection) {
    TraversalCursorRepository::upsert(
        connection,
        &TraversalCursor {
            account_id: "acc-1".into(),
            kind: TraversalKind::Backfill,
            position: None,
            discovered_count: 3,
            persisted_count: 3,
            completed: true,
            last_advanced_at: day_ts(2026, 11, 5),
            resumed: false,
        },
    )
    .unwrap();
    AccountAiConfigRepository::set_enabled(connection, "acc-1", true).unwrap();
    AccountAiConfigRepository::set_embedding_model(
        connection,
        "acc-1",
        EmbeddingModelSpec {
            model: "embed",
            dimensions: 2,
        },
    )
    .unwrap();
    EmbeddingRepository::create(connection, "acc-1", 2).unwrap();
    let entries: Vec<MessageEmbedding> = ["m1", "m2", "m3"]
        .iter()
        .map(|id| MessageEmbedding {
            message_seq: message_seq(connection, id),
            chunk_index: 0,
            vector: vec![1.0, 0.0],
        })
        .collect();
    EmbeddingRepository::write(connection, "acc-1", &entries).unwrap();
}

fn message_seq(connection: &rusqlite::Connection, id: &str) -> i64 {
    connection
        .query_row(
            "SELECT seq FROM messages WHERE account_id='acc-1' AND id=?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

#[tokio::test]
async fn mailbox_overview_reports_counts_date_range_traversal_and_index_state_scoped_to_account() {
    let (_dir, _app, context) = build_context();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(MAILBOX_OVERVIEW_NAME).unwrap();

    assert!(tool.parse(r#"{"unexpected":1}"#).is_err());
    let input = tool.parse("").unwrap();
    assert!(tool.display_target(&input, &context).is_none());

    let empty = execute_safely(Arc::clone(&tool), context.clone(), input.clone()).await;
    assert_eq!(empty.status, ToolOutcomeStatus::Done);
    assert!(empty.content.contains("Account: me@example.com"));
    assert!(empty.content.contains("Emails: 0 across 0 conversations"));
    assert!(empty.content.contains("Inbox unread conversations: 0"));
    assert!(empty.content.contains("Date range: none to none"));
    assert!(empty.content.contains("not finished"));
    assert!(empty.content.contains("Meaning-based search: unavailable"));
    assert!(empty.display.target.is_none());
    assert!(empty.display.count.is_none());

    let connection = context.storage.connection().unwrap();
    seed_overview_messages(&connection);
    seed_overview_index_and_cursor(&connection);
    drop(connection);

    let populated = execute_safely(Arc::clone(&tool), context.clone(), input.clone()).await;
    assert_eq!(populated.status, ToolOutcomeStatus::Done);
    assert!(populated.content.contains("Emails: 3 across 2 conversations"));
    assert!(populated.content.contains("Inbox unread conversations: 1"));
    assert!(populated.content.contains("Date range: 2026-02-10 to 2026-11-04"));
    assert!(populated.content.contains("Mailbox download: complete"));
    assert!(populated.content.contains("Meaning-based search: available"));

    TraversalCursorRepository::upsert(
        &context.storage.connection().unwrap(),
        &TraversalCursor {
            account_id: "acc-1".into(),
            kind: TraversalKind::Reconciliation,
            position: Some("p".into()),
            discovered_count: 3,
            persisted_count: 1,
            completed: false,
            last_advanced_at: day_ts(2026, 11, 6),
            resumed: false,
        },
    )
    .unwrap();
    let reconciling = execute_safely(tool, context, input).await;
    assert!(reconciling.content.contains("reconciling mailbox"));
}

fn seed_labels_fixture(storage: &Storage) {
    let connection = storage.connection().unwrap();
    for (id, name, count) in [
        ("INBOX", "Inbox", 12),
        ("UNREAD", "Unread", 4),
        ("L_BILLS", "Bills", 5),
        ("L_RECEIPTS", "Receipts", 9),
    ] {
        LabelRepository::upsert(
            &connection,
            &Label {
                account_id: "acc-1".into(),
                id: id.into(),
                name: name.into(),
                kind: "user".into(),
                color: None,
                message_count: count,
            },
        )
        .unwrap();
    }
    seed_message(
        &connection,
        SeedMessage {
            account_id: "acc-1",
            id: "m1",
            thread_id: "t1",
            sent_at: day_ts(2026, 3, 1),
            labels: &["INBOX", "UNREAD", "L_BILLS"],
        },
    );
    seed_message(
        &connection,
        SeedMessage {
            account_id: "acc-1",
            id: "m2",
            thread_id: "t2",
            sent_at: day_ts(2026, 3, 2),
            labels: &["INBOX", "L_RECEIPTS"],
        },
    );
}

#[tokio::test]
async fn list_labels_shows_message_and_unread_conversation_counts_with_preview_cap() {
    let (_dir, _app, context) = build_context();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(LIST_LABELS_NAME).unwrap();

    assert!(tool.parse(r#"{"extra":true}"#).is_err());
    let input = tool.parse("{}").unwrap();
    assert!(tool.display_target(&input, &context).is_none());

    let empty = execute_safely(Arc::clone(&tool), context.clone(), input.clone()).await;
    assert_eq!(empty.status, ToolOutcomeStatus::Done);
    assert_eq!(empty.display.count, Some(0));

    seed_labels_fixture(&context.storage);

    let outcome = execute_safely(tool, context, input).await;
    assert_eq!(outcome.status, ToolOutcomeStatus::Done);
    assert_eq!(outcome.display.count, Some(4));
    assert_eq!(outcome.display.preview.len(), 3);
    assert_eq!(outcome.display.more_count, 1);
    assert!(outcome.content.contains("- Inbox: 12 emails, 1 unread conversations"));
    assert!(outcome.content.contains("- Bills: 5 emails, 1 unread conversations"));
    assert!(outcome.content.contains("- Receipts: 9 emails, 0 unread conversations"));
}

fn seed_contacts_fixture(storage: &Storage) {
    let connection = storage.connection().unwrap();
    for _ in 0..5 {
        contacts::observe(
            &connection,
            ContactObservation {
                account_id: "acc-1",
                mailbox: "Anna Berg <anna.berg@acme.com>",
                seen_at: day_ts(2026, 6, 1),
            },
        )
        .unwrap();
    }
    let singles = [
        ("acc-1", "Carl Bergstrom <carl@studio.io>", day_ts(2026, 6, 2)),
        ("acc-1", "berg.ops@north.co", day_ts(2026, 6, 3)),
        ("acc-2", "Secret Berg <secret@other.com>", day_ts(2026, 6, 4)),
    ];
    for (account_id, mailbox, seen_at) in singles {
        contacts::observe(
            &connection,
            ContactObservation {
                account_id: account_id,
                mailbox: mailbox,
                seen_at: seen_at,
            },
        )
        .unwrap();
    }
    for index in 1..=12 {
        contacts::observe(
            &connection,
            ContactObservation {
                account_id: "acc-1",
                mailbox: &format!("Team Member {index} <team{index}@acme.com>"),
                seen_at: day_ts(2026, 7, index),
            },
        )
        .unwrap();
    }
}

#[tokio::test]
async fn lookup_contacts_matches_address_prefix_and_display_name_substring_ordered_by_frequency() {
    let (_dir, _app, context) = build_context();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(LOOKUP_CONTACTS_NAME).unwrap();

    assert!(tool.parse(r#"{"name":"a"}"#).unwrap_err().contains("at least 2 characters"));
    let long_name = "a".repeat(101);
    assert!(tool
        .parse(&format!(r#"{{"name":"{long_name}"}}"#))
        .unwrap_err()
        .contains("at most 100 characters"));

    let canonical_a = tool.parse(r#"{"name":"  Berg  "}"#).unwrap();
    let canonical_b = tool.parse(r#"{"name":"Berg"}"#).unwrap();
    assert_eq!(canonical_a, canonical_b);
    assert_eq!(
        tool.display_target(&canonical_a, &context).as_deref(),
        Some("Berg")
    );

    seed_contacts_fixture(&context.storage);

    let outcome = execute_safely(Arc::clone(&tool), context.clone(), canonical_a).await;
    assert_eq!(outcome.status, ToolOutcomeStatus::Done);
    assert_eq!(outcome.display.count, Some(3));
    assert!(!outcome.content.contains("secret@other.com"));
    let anna_pos = outcome.content.find("anna.berg@acme.com").unwrap();
    let ops_pos = outcome.content.find("berg.ops@north.co").unwrap();
    let carl_pos = outcome.content.find("carl@studio.io").unwrap();
    assert!(anna_pos < ops_pos && ops_pos < carl_pos);

    let capped_input = tool.parse(r#"{"name":"team"}"#).unwrap();
    let capped = execute_safely(Arc::clone(&tool), context.clone(), capped_input).await;
    assert_eq!(capped.display.count, Some(10));
    assert_eq!(capped.display.preview.len(), 3);
    assert_eq!(capped.display.more_count, 7);

    let wildcard_input = tool.parse(r#"{"name":"%%"}"#).unwrap();
    let wildcard = execute_safely(tool, context, wildcard_input).await;
    assert_eq!(wildcard.display.count, Some(0));
    assert!(wildcard.content.contains("from:%%"));
}

#[tokio::test]
async fn current_context_reports_the_time_and_whether_an_email_is_open() {
    let (_directory, _app, context) = build_context();
    let tool = ToolRegistry::default_registry()
        .get(CURRENT_CONTEXT_NAME)
        .unwrap();
    assert!(tool.parse("{\"extra\":1}").is_err());
    let input = tool.parse("").unwrap();

    let closed = execute_safely(Arc::clone(&tool), context.clone(), input.clone()).await;
    assert_eq!(closed.status, ToolOutcomeStatus::Done);
    assert_eq!(closed.display, ToolDisplay::default());
    assert!(closed.content.starts_with("Current date and time: "));
    assert!(closed.content.contains(" (UTC"));
    assert!(closed.content.ends_with("\nThe user has no email open right now."));

    let open_context = ToolContext {
        open_thread_id: Some("thread-1".into()),
        ..context
    };
    let open = execute_safely(tool, open_context, input).await;
    assert!(open
        .content
        .ends_with("\nThe user has an email open right now. If the question could be about it, call current_view."));
}
