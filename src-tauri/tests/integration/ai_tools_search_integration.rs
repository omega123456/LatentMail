use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

use chrono::{TimeZone, Utc};
use latentmail_lib::{
    ai::{
        harness::references::ReferenceStore,
        tools::{
            execute_safely, search_messages::SEARCH_MESSAGES_NAME,
            semantic_search::SEMANTIC_MAX_HITS, Tool, ToolContext, ToolOutcomeStatus, ToolRegistry,
            EMBEDDING_FAILURE_MESSAGE, SEMANTIC_SEARCH_NAME,
        },
        AiService,
    },
    storage::{
        Account, AccountAiConfigRepository, AccountRepository, Attachment, AttachmentRepository,
        EmbeddingModelSpec, EmbeddingRepository, HtmlPresence, Label, LabelMembershipChange,
        LabelRepository, Message, MessageEmbedding, MessageKey, MessageRepository, Storage,
    },
};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

fn day_ts(year: i32, month: u32, day: u32) -> i64 {
    Utc.with_ymd_and_hms(year, month, day, 10, 0, 0)
        .single()
        .unwrap()
        .timestamp()
}

fn build_context() -> (
    tempfile::TempDir,
    tauri::App<tauri::test::MockRuntime>,
    ToolContext<tauri::test::MockRuntime>,
) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    seed_accounts_and_labels(&storage);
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
        result_char_cap: 14_000,
        pdf_timeout: Duration::from_secs(15),
        semantic_available: true,
        available_tools: Vec::new(),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    (directory, app, context)
}

fn seed_accounts_and_labels(storage: &Storage) {
    let connection = storage.connection().unwrap();
    for (id, email) in [("acc-1", "me@example.com"), ("acc-2", "other@example.com")] {
        AccountRepository::upsert(
            &connection,
            &Account {
                id: id.into(),
                email: email.into(),
                display_name: id.into(),
                avatar_url: None,
                history_id: None,
                needs_reauthentication: false,
                created_at: day_ts(2026, 1, 1),
                updated_at: day_ts(2026, 1, 1),
            },
        )
        .unwrap();
        for (label_id, name) in [
            ("INBOX", "Inbox"),
            ("TRASH", "Trash"),
            ("SPAM", "Spam"),
            ("DRAFT", "Drafts"),
            ("UNREAD", "Unread"),
            ("STARRED", "Starred"),
            ("L_BILLS", "Bills"),
            ("L_PROJECTS", "Work Projects"),
        ] {
            LabelRepository::upsert(
                &connection,
                &Label {
                    account_id: id.into(),
                    id: label_id.into(),
                    name: name.into(),
                    kind: "user".into(),
                    color: None,
                    message_count: 0,
                },
            )
            .unwrap();
        }
    }
}

struct SeedEmail<'a> {
    account_id: &'a str,
    id: &'a str,
    sender: &'a str,
    recipients: &'a str,
    subject: &'a str,
    body: &'a str,
    sent_at: i64,
    labels: &'a [&'a str],
    has_attachment: bool,
}

fn seed_email(connection: &rusqlite::Connection, email: SeedEmail<'_>) -> i64 {
    MessageRepository::write_full_state(
        connection,
        &Message {
            account_id: email.account_id.into(),
            id: email.id.into(),
            thread_id: format!("thr-{}", email.id),
            rfc_message_id: None,
            sender: email.sender.into(),
            recipients: email.recipients.into(),
            subject: email.subject.into(),
            sent_at: email.sent_at,
            snippet: email.body.into(),
            html_body: None,
            plain_body: Some(email.body.into()),
            has_attachments: email.has_attachment,
            is_unread: email.labels.contains(&"UNREAD"),
            is_starred: email.labels.contains(&"STARRED"),
            history_id: 1,
            truncated_body: Some(email.body.into()),
            html_presence: HtmlPresence::Absent,
        },
    )
    .unwrap();
    let key = MessageKey {
        account_id: email.account_id,
        message_id: email.id,
    };
    for label_id in email.labels {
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
    if email.has_attachment {
        AttachmentRepository::replace_for_message(
            connection,
            key,
            &[Attachment {
                attachment_id: format!("att-{}", email.id),
                filename: "bill.pdf".into(),
                mime_type: "application/pdf".into(),
                size: 1024,
                position: 0,
            }],
        )
        .unwrap();
    }
    connection
        .query_row(
            "SELECT seq FROM messages WHERE account_id=?1 AND id=?2",
            rusqlite::params![email.account_id, email.id],
            |row| row.get(0),
        )
        .unwrap()
}

fn seed_search_bills(connection: &rusqlite::Connection) {
    for index in 1..=12 {
        seed_email(
            connection,
            SeedEmail {
                account_id: "acc-1",
                id: &format!("m-{index:02}"),
                sender: "Northgrid <billing@northgrid.co.uk>",
                recipients: "me@example.com",
                subject: &format!("Electricity bill #{index:02}"),
                body: &format!("Invoice number {index:02} for electricity supply."),
                sent_at: day_ts(2026, 1, index),
                labels: match index == 12 {
                    true => &["INBOX", "L_BILLS", "UNREAD", "STARRED"],
                    false => &["INBOX", "L_BILLS"],
                },
                has_attachment: index == 12,
            },
        );
    }
}

fn seed_scoped_messages(connection: &rusqlite::Connection) {
    let entries = [
        ("acc-1", "m-trash", "Deleted electricity bill", day_ts(2026, 2, 1), "TRASH"),
        ("acc-1", "m-spam", "Spam electricity offer", day_ts(2026, 2, 2), "SPAM"),
        ("acc-1", "m-draft", "Draft electricity dispute", day_ts(2026, 2, 3), "DRAFT"),
        ("acc-2", "m-other-acc", "Other account electricity", day_ts(2026, 2, 4), "INBOX"),
    ];
    for (account_id, id, subject, sent_at, label) in entries {
        seed_email(
            connection,
            SeedEmail {
                account_id: account_id,
                id: id,
                sender: "sender@example.com",
                recipients: "me@example.com",
                subject: subject,
                body: "Electricity text.",
                sent_at: sent_at,
                labels: &[label],
                has_attachment: false,
            },
        );
    }
}

async fn run_search_query(
    tool: &Arc<dyn Tool<tauri::test::MockRuntime>>,
    context: &ToolContext<tauri::test::MockRuntime>,
    args: &str,
) -> latentmail_lib::ai::tools::ToolOutcome {
    let parsed = tool.parse(args).unwrap();
    execute_safely(Arc::clone(tool), context.clone(), parsed).await
}

#[tokio::test]
async fn search_messages_handles_empty_query_sorting_and_paging() {
    let (_dir, _app, context) = build_context();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEARCH_MESSAGES_NAME).unwrap();

    assert_eq!(
        tool.parse("").unwrap(),
        tool.parse(r#"{"query":"   ","sort":"newest","offset":0}"#)
            .unwrap()
    );
    assert!(tool.parse(r#"{"offset":501}"#).unwrap_err().contains("at most 500"));
    assert!(tool.parse(r#"{"sort":"random"}"#).is_err());

    let connection = context.storage.connection().unwrap();
    seed_search_bills(&connection);
    seed_scoped_messages(&connection);
    drop(connection);

    let empty_input = tool.parse("{}").unwrap();
    assert!(tool.display_target(&empty_input, &context).is_none());
    let page1 = execute_safely(Arc::clone(&tool), context.clone(), empty_input).await;
    assert_eq!(page1.status, ToolOutcomeStatus::Done);
    assert_eq!(page1.display.count, Some(12));
    assert_eq!(page1.display.preview.len(), 3);
    assert_eq!(page1.display.more_count, 9);
    assert_eq!(page1.display.references.newly_assigned.len(), 10);
    assert!(page1.content.contains("Found 12 matching emails (showing 1-10):"));
    assert!(page1.content.contains("Electricity bill #12"));
    assert!(page1.content.contains("Status: unread, starred"));
    assert!(page1.content.contains("Attachments: 1"));
    assert!(page1.content.contains("offset 10"));
    assert!(!page1.content.contains("Deleted electricity bill"));
    assert!(!page1.content.contains("Other account electricity"));

    let page2 = run_search_query(&tool, &context, r#"{"offset":10}"#).await;
    assert_eq!(page2.display.count, Some(12));
    assert_eq!(page2.display.references.newly_assigned.len(), 2);
    assert!(page2.content.contains("showing 11-12"));
    assert!(page2.content.contains("Electricity bill #01"));

    let oldest = run_search_query(
        &tool,
        &context,
        r#"{"query":"electricity label:bills","sort":"oldest"}"#,
    )
    .await;
    assert_eq!(oldest.display.count, Some(12));
    assert!(oldest.display.references.newly_assigned.is_empty());
    assert_eq!(oldest.display.references.shown.len(), 10);
    assert!(
        oldest.content.find("Electricity bill #01").unwrap()
            < oldest.content.find("Electricity bill #02").unwrap()
    );
}

#[tokio::test]
async fn search_messages_resolves_labels_lifts_scope_and_reports_unknown_labels() {
    let (_dir, _app, context) = build_context();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEARCH_MESSAGES_NAME).unwrap();

    let connection = context.storage.connection().unwrap();
    seed_search_bills(&connection);
    seed_scoped_messages(&connection);
    drop(connection);

    let by_id = run_search_query(
        &tool,
        &context,
        r#"{"query":"label:l_bills is:unread has:attachment"}"#,
    )
    .await;
    assert_eq!(by_id.display.count, Some(1));
    assert!(by_id.content.contains("Electricity bill #12"));

    for (query, expected_subject) in [
        ("in:trash", "Deleted electricity bill"),
        ("label:Spam", "Spam electricity offer"),
        ("in:drafts", "Draft electricity dispute"),
    ] {
        let result = run_search_query(
            &tool,
            &context,
            &serde_json::json!({"query": query}).to_string(),
        )
        .await;
        assert_eq!(result.display.count, Some(1));
        assert!(result.content.contains(expected_subject));
    }

    let unknown = run_search_query(&tool, &context, r#"{"query":"label:NonExistent"}"#).await;
    assert_eq!(unknown.status, ToolOutcomeStatus::Failed);
    assert!(unknown.content.contains("list_labels"));
    assert!(unknown.content.contains("Example:"));

    let empty = run_search_query(&tool, &context, r#"{"query":"xylophone"}"#).await;
    assert_eq!(empty.status, ToolOutcomeStatus::Done);
    assert_eq!(empty.display.count, Some(0));

    let beyond_total = run_search_query(&tool, &context, r#"{"offset":100}"#).await;
    assert_eq!(beyond_total.status, ToolOutcomeStatus::Done);
    assert!(beyond_total.content.contains("No results at offset 100"));

    let huge_query = "a".repeat(2049);
    assert!(tool
        .parse(&serde_json::json!({"query": huge_query}).to_string())
        .is_err());
}

fn seed_semantic_config(connection: &rusqlite::Connection, server_uri: &str) {
    AccountAiConfigRepository::set_enabled(connection, "acc-1", true).unwrap();
    AccountAiConfigRepository::set_base_url(connection, "acc-1", &format!("{server_uri}/v1/"))
        .unwrap();
    AccountAiConfigRepository::set_embedding_model(
        connection,
        "acc-1",
        EmbeddingModelSpec {
            model: "embed-model",
            dimensions: 2,
        },
    )
    .unwrap();
    EmbeddingRepository::create(connection, "acc-1", 2).unwrap();
}

fn write_semantic_vectors(connection: &rusqlite::Connection, seqs: &[i64]) {
    let entries = [
        (seqs[0], 0, vec![0.99, 0.05]),
        (seqs[0], 1, vec![0.8, 0.5]),
        (seqs[1], 0, vec![0.9, 0.3]),
        (seqs[2], 0, vec![-1.0, 0.0]),
    ]
    .into_iter()
    .map(|(message_seq, chunk_index, vector)| MessageEmbedding {
        message_seq: message_seq,
        chunk_index: chunk_index,
        vector: vector,
    })
    .collect::<Vec<_>>();
    EmbeddingRepository::write(connection, "acc-1", &entries).unwrap();
}

fn seed_semantic_index(storage: &Storage, server_uri: &str) {
    let connection = storage.connection().unwrap();
    seed_semantic_config(&connection, server_uri);
    let rows = [
        (
            "sem-1",
            "Bob Builder <bob@roofing.example>",
            "Roof repair estimate",
            "Here is the updated roof repair estimate for tile replacement.",
            day_ts(2026, 4, 15),
            &["INBOX", "L_BILLS"][..],
            true,
        ),
        (
            "sem-2",
            "Carol <carol@roofing.example>",
            "Unread gutter inspection",
            "We inspected the gutters and roof flashing last Tuesday.",
            day_ts(2026, 4, 20),
            &["INBOX", "UNREAD", "L_BILLS"][..],
            false,
        ),
        (
            "sem-far",
            "Newsletter <news@example.com>",
            "Unrelated topic",
            "Gardening tips for summer.",
            day_ts(2026, 4, 21),
            &["INBOX", "L_BILLS"][..],
            false,
        ),
    ];
    let seqs: Vec<i64> = rows
        .into_iter()
        .map(|(id, sender, subject, body, sent_at, labels, has_attachment)| {
            seed_email(
                &connection,
                SeedEmail {
                    account_id: "acc-1",
                    id: id,
                    sender: sender,
                    recipients: "me@example.com",
                    subject: subject,
                    body: body,
                    sent_at: sent_at,
                    labels: labels,
                    has_attachment: has_attachment,
                },
            )
        })
        .collect();
    write_semantic_vectors(&connection, &seqs);
}

#[test]
fn semantic_search_rejects_invalid_queries_negations_free_text_unlisted_and_duplicate_filters() {
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEMANTIC_SEARCH_NAME).unwrap();

    assert!(tool.parse(r#"{"query":"a"}"#).unwrap_err().contains("at least 2"));
    let too_long = "w".repeat(201);
    assert!(tool
        .parse(&format!(r#"{{"query":"{too_long}"}}"#))
        .unwrap_err()
        .contains("at most 200"));

    for bad_filter in [
        "-from:alice@example.com",
        "-is:unread",
        "-invoice",
        "freeword",
        "from:alice@example.com extra",
        "subject:roof",
        "in:inbox",
        "is:unstarred",
        "has:drive",
        "from:",
        "from:a@x.com from:b@x.com",
        "to:a@x.com to:b@x.com",
        "label:Inbox label:Bills",
        "is:unread is:read",
        "is:starred is:starred",
        "has:attachment has:attachment",
        "after:2026-01-01 newer_than:7d",
        "before:2026-06-01 older_than:30d",
        "after:not-a-date",
        "older_than:5w",
    ] {
        let payload = serde_json::json!({"query": "roof repair", "filter": bad_filter}).to_string();
        let error = tool
            .parse(&payload)
            .expect_err(&format!("filter {bad_filter:?} must be rejected"));
        assert!(error.contains("Example:"), "missing example for {bad_filter}: {error}");
    }
}

#[tokio::test]
async fn semantic_search_resolves_labels_allows_is_read_and_returns_ranked_passages() {
    let (_dir, _app, context) = build_context();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEMANTIC_SEARCH_NAME).unwrap();

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/embeddings"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [{ "embedding": [1.0, 0.0] }]
        })))
        .expect(2)
        .mount(&server)
        .await;
    seed_semantic_index(&context.storage, &server.uri());

    let unknown_label = run_search_query(
        &tool,
        &context,
        r#"{"query":"roof repair","filter":"label:MissingLabel"}"#,
    )
    .await;
    assert_eq!(unknown_label.status, ToolOutcomeStatus::Failed);
    assert!(unknown_label.content.contains("list_labels"));

    let valid_input = tool
        .parse(r#"{"query":"  roof repair quote  ","filter":"is:read label:l_bills"}"#)
        .unwrap();
    assert_eq!(
        tool.display_target(&valid_input, &context).as_deref(),
        Some("roof repair quote · is:read label:l_bills")
    );
    let filtered = execute_safely(Arc::clone(&tool), context.clone(), valid_input).await;
    assert_eq!(
        filtered.status,
        ToolOutcomeStatus::Done,
        "filtered semantic search failed: {}",
        filtered.content
    );
    assert_eq!(filtered.display.count, Some(1));
    assert_eq!(filtered.display.references.newly_assigned, vec![1]);
    assert!(filtered.content.contains("Roof repair estimate"));
    assert!(filtered.content.contains("tile replacement"));
    assert!(!filtered.content.contains("Unread gutter inspection"));
    assert!(!filtered.content.contains("Unrelated topic"));

    let unfiltered_input = tool.parse(r#"{"query":"roof repair"}"#).unwrap();
    assert_eq!(
        tool.display_target(&unfiltered_input, &context).as_deref(),
        Some("roof repair")
    );
    let unfiltered = execute_safely(tool, context, unfiltered_input).await;
    assert_eq!(unfiltered.status, ToolOutcomeStatus::Done);
    assert_eq!(unfiltered.display.count, Some(2));
    assert_eq!(unfiltered.display.references.newly_assigned, vec![2]);
    assert_eq!(unfiltered.display.references.shown, vec![1, 2]);
    assert!(
        unfiltered.content.find("Roof repair estimate").unwrap()
            < unfiltered.content.find("Unread gutter inspection").unwrap()
    );

    server.verify().await;
}

#[tokio::test]
async fn semantic_search_accepts_all_allowed_filters_and_fails_when_index_is_unusable() {
    let (_dir, _app, context) = build_context();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEMANTIC_SEARCH_NAME).unwrap();

    for filter in [
        r#"from:bob@roofing.example to:me@example.com label:"Work Projects" is:unread is:starred has:attachment after:2026-01-01 before:2026-12-31"#,
        "is:read newer_than:30d older_than:1d",
    ] {
        let payload = serde_json::json!({"query": "roof repair", "filter": filter}).to_string();
        assert!(tool.parse(&payload).is_ok(), "filter should be allowed: {filter}");
    }

    let unusable = run_search_query(&tool, &context, r#"{"query":"roof repair"}"#).await;
    assert_eq!(unusable.status, ToolOutcomeStatus::Failed);
    assert!(unusable.content.contains("not available"));
}

const LONG_SUBJECT_REPEATS: usize = 30;
const LONG_SUBJECT_EMAILS: u32 = 12;
const FIRST_PAGE_ROWS: usize = 10;

fn long_subject(index: u32) -> String {
    format!("Electricity bill #{index:02} ").repeat(LONG_SUBJECT_REPEATS)
}

fn seed_long_subject_emails(connection: &rusqlite::Connection, count: u32) -> Vec<i64> {
    (1..=count)
        .map(|index| {
            seed_email(
                connection,
                SeedEmail {
                    account_id: "acc-1",
                    id: &format!("long-{index:02}"),
                    sender: "Northgrid <billing@northgrid.co.uk>",
                    recipients: "me@example.com",
                    subject: &long_subject(index),
                    body: &format!("Roof repair invoice number {index:02}."),
                    sent_at: day_ts(2026, 3, index),
                    labels: &["INBOX"],
                    has_attachment: false,
                },
            )
        })
        .collect()
}

fn assert_rows_present(content: &str, row_count: usize) {
    for reference in 1..=row_count {
        assert!(
            content.contains(&format!("\n[{reference}] ")),
            "missing row {reference}"
        );
    }
}

#[tokio::test]
async fn search_messages_keeps_every_row_and_the_next_page_footer_within_the_minimum_cap() {
    let (_dir, _app, mut context) = build_context();
    context.result_char_cap = crate::ai_tools_read_integration::minimum_window_result_char_cap();
    seed_long_subject_emails(&context.storage.connection().unwrap(), LONG_SUBJECT_EMAILS);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEARCH_MESSAGES_NAME).unwrap();

    let page = run_search_query(&tool, &context, "{}").await;
    assert_eq!(page.status, ToolOutcomeStatus::Done);
    assert!(page.content.chars().count() <= context.result_char_cap);
    assert_rows_present(&page.content, FIRST_PAGE_ROWS);
    assert!(page.content.ends_with(
        "More results available. Call search_messages with offset 10 for the next page."
    ));
}

#[tokio::test]
async fn semantic_search_keeps_every_hit_within_the_minimum_cap() {
    let (_dir, _app, mut context) = build_context();
    context.result_char_cap = crate::ai_tools_read_integration::minimum_window_result_char_cap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/embeddings"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [{ "embedding": [1.0, 0.0] }]
        })))
        .mount(&server)
        .await;
    let connection = context.storage.connection().unwrap();
    seed_semantic_config(&connection, &server.uri());
    let seqs = seed_long_subject_emails(&connection, LONG_SUBJECT_EMAILS);
    let vectors: Vec<MessageEmbedding> = seqs
        .into_iter()
        .map(|message_seq| MessageEmbedding {
            message_seq: message_seq,
            chunk_index: 0,
            vector: vec![1.0, 0.0],
        })
        .collect();
    EmbeddingRepository::write(&connection, "acc-1", &vectors).unwrap();
    drop(connection);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEMANTIC_SEARCH_NAME).unwrap();

    let hits = run_search_query(&tool, &context, r#"{"query":"roof repair"}"#).await;
    assert_eq!(hits.status, ToolOutcomeStatus::Done, "{}", hits.content);
    assert_eq!(hits.display.count, Some(SEMANTIC_MAX_HITS));
    assert!(hits.content.chars().count() <= context.result_char_cap);
    assert_rows_present(&hits.content, SEMANTIC_MAX_HITS);
}

#[tokio::test]
async fn semantic_search_reports_only_the_approved_text_when_the_embedding_provider_fails() {
    let (_dir, _app, context) = build_context();
    let server = MockServer::start().await;
    let internal_detail = "upstream vault at /srv/embeddings/secret.sqlite rejected the key";
    Mock::given(method("POST"))
        .and(path("/v1/embeddings"))
        .respond_with(ResponseTemplate::new(401).set_body_string(internal_detail))
        .mount(&server)
        .await;
    seed_semantic_index(&context.storage, &server.uri());
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(SEMANTIC_SEARCH_NAME).unwrap();

    let failed = run_search_query(&tool, &context, r#"{"query":"roof repair"}"#).await;
    assert_eq!(failed.status, ToolOutcomeStatus::Failed);
    assert_eq!(failed.content, EMBEDDING_FAILURE_MESSAGE);
    assert_eq!(failed.display.error.as_deref(), Some(EMBEDDING_FAILURE_MESSAGE));
}
