use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{TimeZone, Utc};
use latentmail_lib::{
    ai::{
        harness::references::{MessageIdentity, ReferenceStore},
        tools::{
            execute_safely, read_attachment::READ_ATTACHMENT_NAME, Tool, ToolContext,
            ToolOutcomeStatus, ToolRegistry, ATTACHMENT_DOWNLOAD_FAILURE_MESSAGE,
            STORAGE_FAILURE_MESSAGE,
        },
        AiService,
    },
    attachments::AttachmentCache,
    auth::AuthService,
    storage::{
        Account, AccountRepository, Attachment, AttachmentRepository, HtmlPresence, Message,
        MessageKey, MessageRepository, Storage,
    },
};
use tauri::Manager;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

pub(super) const SINGLE_PAGE_PDF: &[u8] = include_bytes!("../fixtures/pdf/single-page-text.pdf");
const IMAGE_ONLY_PDF: &[u8] = include_bytes!("../fixtures/pdf/image-only.pdf");
const TRUNCATED_PDF: &[u8] = include_bytes!("../fixtures/pdf/truncated.pdf");

fn day_ts(year: i32, month: u32, day: u32) -> i64 {
    Utc.with_ymd_and_hms(year, month, day, 10, 0, 0)
        .single()
        .unwrap()
        .timestamp()
}

fn seed_base_account_and_message(storage: &Storage) {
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
    MessageRepository::write_full_state(
        &connection,
        &Message {
            account_id: "acc-1".into(),
            id: "msg-att".into(),
            thread_id: "thr-att".into(),
            rfc_message_id: None,
            sender: "billing@northgrid.co.uk".into(),
            recipients: "me@example.com".into(),
            subject: "Attachments bundle".into(),
            sent_at: day_ts(2026, 12, 3),
            snippet: "See attached files".into(),
            html_body: None,
            plain_body: Some("See attached files".into()),
            has_attachments: true,
            is_unread: false,
            is_starred: false,
            history_id: 1,
            truncated_body: None,
            html_presence: HtmlPresence::Absent,
        },
    )
    .unwrap();
}

fn build_context(
    result_char_cap: usize,
) -> (
    tempfile::TempDir,
    tauri::App<tauri::test::MockRuntime>,
    ToolContext<tauri::test::MockRuntime>,
) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    let cache = AttachmentCache::new(directory.path().join("attachments")).unwrap();
    seed_base_account_and_message(&storage);

    let app = crate::support::app();
    app.manage(AuthService::new(storage.clone()));
    app.manage(crate::support::sync_engine(&storage));
    app.manage(cache);
    app.manage(storage.clone());

    let references = ReferenceStore::new();
    references
        .assign(MessageIdentity {
            message_id: "msg-att".into(),
            thread_id: "thr-att".into(),
            sender: "billing@northgrid.co.uk".into(),
            subject: "Attachments bundle".into(),
            sent_at: day_ts(2026, 12, 3),
        })
        .unwrap();

    let context = ToolContext {
        app: app.handle().clone(),
        storage: storage.clone(),
        service: AiService::new(storage),
        account_id: "acc-1".into(),
        account_email: "me@example.com".into(),
        open_thread_id: None,
        references: references,
        result_char_cap: result_char_cap,
        pdf_timeout: Duration::from_secs(15),
        semantic_available: false,
        available_tools: Vec::new(),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    (directory, app, context)
}

fn attachment_specs() -> Vec<Attachment> {
    let specs: &[(&str, &str, &str, i64)] = &[
        ("a-txt", "notes.txt", "text/plain; charset=utf-8", 1200),
        ("a-csv", "rates.csv", "text/csv", 40),
        ("a-md", "readme.md", "application/octet-stream", 32),
        ("a-html", "summary.html", "text/html", 64),
        ("a-ics", "invite.ics", "text/calendar", 64),
        ("a-eml", "forwarded.eml", "message/rfc822", 64),
        ("a-pdf", "bill.pdf", "application/pdf", SINGLE_PAGE_PDF.len() as i64),
        ("a-scan", "scan.pdf", "application/pdf", IMAGE_ONLY_PDF.len() as i64),
        ("a-broken", "broken.pdf", "application/pdf", TRUNCATED_PDF.len() as i64),
        ("a-img", "photo.png", "image/png", 5000),
        ("a-zip", "archive.zip", "application/zip", 9000),
        ("a-docx", "contract.docx", "application/octet-stream", 9000),
    ];
    specs
        .iter()
        .enumerate()
        .map(|(position, (id, filename, mime_type, size))| Attachment {
            attachment_id: (*id).to_owned(),
            filename: (*filename).to_owned(),
            mime_type: (*mime_type).to_owned(),
            size: *size,
            position: position as i64,
        })
        .collect()
}

pub(super) async fn mount_attachment(server: &MockServer, attachment_id: &str, bytes: &[u8]) {
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    Mock::given(method("GET"))
        .and(path(format!(
            "/users/me/messages/msg-att/attachments/{attachment_id}"
        )))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "data": encoded })),
        )
        .expect(1)
        .mount(server)
        .await;
}

async fn mount_gmail_attachments() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "tok",
            "token_type": "Bearer",
        })))
        .mount(&server)
        .await;
    let long_txt = format!("Start of notes. {}", "Detailed line entry. ".repeat(50));
    mount_attachment(&server, "a-txt", long_txt.as_bytes()).await;
    mount_attachment(&server, "a-csv", b"month,amount\nNov,112.40\n").await;
    mount_attachment(&server, "a-md", b"# Tariff Guide\nFixed rate.").await;
    mount_attachment(&server, "a-html", b"<h2>Statement</h2><p>Paid in full.</p>").await;
    mount_attachment(&server, "a-ics", b"BEGIN:VCALENDAR\nSUMMARY:Meter reading\nEND:VCALENDAR")
        .await;
    mount_attachment(&server, "a-eml", b"From: a@b.com\nSubject: Attached\n\nOriginal body.").await;
    mount_attachment(&server, "a-pdf", SINGLE_PAGE_PDF).await;
    mount_attachment(&server, "a-scan", IMAGE_ONLY_PDF).await;
    mount_attachment(&server, "a-broken", TRUNCATED_PDF).await;
    crate::support::set_env("LATENTMAIL_GOOGLE_CLIENT_ID", "client");
    crate::support::set_env("LATENTMAIL_GOOGLE_TOKEN_URL", format!("{}/token", server.uri()));
    crate::support::set_env("LATENTMAIL_GMAIL_BASE_URL", server.uri());
    latentmail_lib::auth::save_refresh_token("acc-1", "refresh-token").unwrap();
    server
}

async fn run_attachment(
    tool: &Arc<dyn Tool<tauri::test::MockRuntime>>,
    context: &ToolContext<tauri::test::MockRuntime>,
    args: &str,
) -> latentmail_lib::ai::tools::ToolOutcome {
    let parsed = tool.parse(args).unwrap();
    execute_safely(Arc::clone(tool), context.clone(), parsed).await
}

async fn assert_supported_attachments(
    tool: &Arc<dyn Tool<tauri::test::MockRuntime>>,
    context: &ToolContext<tauri::test::MockRuntime>,
) {
    let txt_input = tool.parse(r#"{"ref":1,"attachment":1}"#).unwrap();
    assert_eq!(
        tool.display_target(&txt_input, context).as_deref(),
        Some("notes.txt")
    );
    let txt_part1 = execute_safely(Arc::clone(tool), context.clone(), txt_input).await;
    assert_eq!(
        txt_part1.status,
        ToolOutcomeStatus::Done,
        "txt_part1 failed: {}",
        txt_part1.content
    );
    assert!(txt_part1.display.count.is_none());
    assert!(txt_part1.display.references.newly_assigned.is_empty());
    assert_eq!(txt_part1.display.references.shown, vec![1]);
    assert!(txt_part1.content.contains("Start of notes."));
    assert!(txt_part1
        .content
        .contains("Call read_attachment with ref 1, attachment 1, and offset"));

    let txt_part2 = run_attachment(tool, context, r#"{"ref":1,"attachment":1,"offset":400}"#).await;
    assert_eq!(txt_part2.status, ToolOutcomeStatus::Done);
    assert!(txt_part2.content.contains("Detailed line entry."));

    let txt_past_end =
        run_attachment(tool, context, r#"{"ref":1,"attachment":1,"offset":99999}"#).await;
    assert_eq!(txt_past_end.status, ToolOutcomeStatus::Failed);
    assert!(txt_past_end.content.contains("past the end"));

    for (number, expected_text) in [
        (2, "Nov,112.40"),
        (3, "Tariff Guide"),
        (4, "Paid in full."),
        (5, "SUMMARY:Meter reading"),
        (6, "Original body."),
        (7, "Northgrid electricity bill total 112.40 GBP"),
    ] {
        let outcome =
            run_attachment(tool, context, &format!(r#"{{"ref":1,"attachment":{number}}}"#)).await;
        assert_eq!(outcome.status, ToolOutcomeStatus::Done);
        assert!(outcome.content.contains(expected_text));
    }
}

async fn assert_pdf_failures_and_unsupported_types(
    tool: &Arc<dyn Tool<tauri::test::MockRuntime>>,
    context: &ToolContext<tauri::test::MockRuntime>,
) {
    let scan = run_attachment(tool, context, r#"{"ref":1,"attachment":8}"#).await;
    assert_eq!(scan.status, ToolOutcomeStatus::Done);
    assert!(scan
        .content
        .contains("no extractable text (it may be a scanned image)"));
    assert_eq!(scan.display.references.shown, vec![1]);

    let broken = run_attachment(tool, context, r#"{"ref":1,"attachment":9}"#).await;
    assert_eq!(broken.status, ToolOutcomeStatus::Failed);
    assert!(broken.content.contains("could not extract text"));

    for (number, expected_type) in [(10, "an image"), (11, "a ZIP archive"), (12, "a Word document")]
    {
        let unsupported =
            run_attachment(tool, context, &format!(r#"{{"ref":1,"attachment":{number}}}"#)).await;
        assert_eq!(unsupported.status, ToolOutcomeStatus::Failed);
        assert!(unsupported.content.contains(expected_type));
        assert!(unsupported.content.contains("PDFs can be read"));
    }

    let out_of_range = run_attachment(tool, context, r#"{"ref":1,"attachment":99}"#).await;
    assert_eq!(out_of_range.status, ToolOutcomeStatus::Failed);
    assert!(out_of_range.content.contains("does not exist"));

    let unknown_ref = run_attachment(tool, context, r#"{"ref":55,"attachment":1}"#).await;
    assert_eq!(unknown_ref.status, ToolOutcomeStatus::Failed);
    assert!(unknown_ref.content.contains("Unknown email reference [55]"));
}

#[tokio::test]
async fn read_attachment_handles_supported_types_pdfs_paging_and_unsupported_types() {
    let (_dir, _app, context) = build_context(900);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(READ_ATTACHMENT_NAME).unwrap();

    assert!(tool.parse(r#"{"ref":0,"attachment":1}"#).is_err());
    assert!(tool.parse(r#"{"ref":1,"attachment":0}"#).is_err());

    AttachmentRepository::replace_for_message(
        &context.storage.connection().unwrap(),
        MessageKey {
            account_id: "acc-1",
            message_id: "msg-att",
        },
        &attachment_specs(),
    )
    .unwrap();

    let server = mount_gmail_attachments().await;
    assert_supported_attachments(&tool, &context).await;
    assert_pdf_failures_and_unsupported_types(&tool, &context).await;
    server.verify().await;
}

#[tokio::test]
async fn read_attachment_reports_messages_without_attachments_and_unknown_mime_types() {
    let (_dir, _app, context) = build_context(900);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(READ_ATTACHMENT_NAME).unwrap();

    let none = run_attachment(&tool, &context, r#"{"ref":1,"attachment":1}"#).await;
    assert_eq!(none.status, ToolOutcomeStatus::Failed);
    assert!(none.content.contains("has no attachments"));

    AttachmentRepository::replace_for_message(
        &context.storage.connection().unwrap(),
        MessageKey {
            account_id: "acc-1",
            message_id: "msg-att",
        },
        &[Attachment {
            attachment_id: "a-bin".into(),
            filename: "blob.bin".into(),
            mime_type: "application/x-custom-binary".into(),
            size: 2_500_000,
            position: 0,
        }],
    )
    .unwrap();
    let custom = run_attachment(&tool, &context, r#"{"ref":1,"attachment":1}"#).await;
    assert_eq!(custom.status, ToolOutcomeStatus::Failed);
    assert!(custom.content.contains("application/x-custom-binary"));
}

pub(super) const HIDE_ATTACHMENTS_TABLE: &str =
    "ALTER TABLE message_attachments RENAME TO message_attachments_hidden_by_test";

#[tokio::test]
async fn read_attachment_reports_only_approved_text_when_storage_fails() {
    let (_dir, _app, context) = build_context(900);
    context
        .storage
        .connection()
        .unwrap()
        .execute_batch(HIDE_ATTACHMENTS_TABLE)
        .unwrap();
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(READ_ATTACHMENT_NAME).unwrap();

    let failed = run_attachment(&tool, &context, r#"{"ref":1,"attachment":1}"#).await;
    assert_eq!(failed.status, ToolOutcomeStatus::Failed);
    assert_eq!(failed.content, STORAGE_FAILURE_MESSAGE);
    assert_eq!(
        failed.display.error.as_deref(),
        Some(STORAGE_FAILURE_MESSAGE)
    );
}

#[tokio::test]
async fn read_attachment_reports_only_approved_text_when_the_download_fails() {
    let (_dir, _app, context) = build_context(900);
    AttachmentRepository::replace_for_message(
        &context.storage.connection().unwrap(),
        MessageKey {
            account_id: "acc-1",
            message_id: "msg-att",
        },
        &attachment_specs(),
    )
    .unwrap();
    let _gmail = crate::ai_tools_read_integration::mount_gmail_server().await;
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let tool = registry.get(READ_ATTACHMENT_NAME).unwrap();

    let failed = run_attachment(&tool, &context, r#"{"ref":1,"attachment":1}"#).await;
    assert_eq!(failed.status, ToolOutcomeStatus::Failed);
    assert_eq!(failed.content, ATTACHMENT_DOWNLOAD_FAILURE_MESSAGE);
    assert_eq!(
        failed.display.error.as_deref(),
        Some(ATTACHMENT_DOWNLOAD_FAILURE_MESSAGE)
    );
}
