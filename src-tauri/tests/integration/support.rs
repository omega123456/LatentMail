use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use latentmail_lib::{
    ai::{
        harness::{references::AssignedReference, transcript::ExchangeStart},
        tools::DisplayedReferences,
    },
    queue::{Executor, QueueError, QueueEventSink, QueueOperation},
    storage::{
        Account, AccountRepository, Attachment, AttachmentRepository, HtmlPresence, Label,
        LabelMembershipChange, LabelRepository, Message, MessageKey, MessageRepository, Storage,
    },
    sync::{noop_event_sink, SyncEngine, SyncEngineDeps, WorkRegistry},
};
use chrono::{TimeZone, Utc};
use tokio::sync::{mpsc, oneshot};

pub fn app() -> tauri::App<tauri::test::MockRuntime> {
    tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .expect("mock tauri app builds")
}

pub fn events_channel() -> (
    QueueEventSink,
    mpsc::UnboundedReceiver<(&'static str, serde_json::Value)>,
) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let sink: QueueEventSink = Arc::new(move |event, payload| {
        let _ = sender.send((event, payload));
    });
    (sink, receiver)
}

pub async fn wait_for_item_status(
    receiver: &mut mpsc::UnboundedReceiver<(&'static str, serde_json::Value)>,
    id: &str,
    status: &str,
) {
    loop {
        let (event, payload) = receiver.recv().await.expect("event stream stays open");
        if event == latentmail_lib::events::QUEUE_ITEM
            && payload["id"] == id
            && payload["status"] == status
        {
            return;
        }
    }
}

pub fn controllable_executor() -> (
    Executor,
    mpsc::UnboundedReceiver<(String, oneshot::Sender<()>)>,
) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let executor: Executor = Arc::new(move |operation: QueueOperation| {
        let sender = sender.clone();
        Box::pin(async move {
            let (release_sender, release_receiver) = oneshot::channel();
            let _ = sender.send((operation.id, release_sender));
            let _ = release_receiver.await;
            Ok(())
        })
    });
    (executor, receiver)
}

pub fn sync_engine(storage: &Storage) -> Arc<SyncEngine> {
    let registry = WorkRegistry::new();
    let queue = latentmail_lib::sync::create_queue_engine(250, 250, registry.clone());
    SyncEngine::new(SyncEngineDeps {
        storage: storage.clone(),
        queue: queue,
        registry: registry,
        events: noop_event_sink(),
    })
}

pub fn account(id: &str, email: &str, display_name: &str) -> Account {
    Account {
        id: id.to_owned(),
        email: email.to_owned(),
        display_name: display_name.to_owned(),
        avatar_url: None,
        history_id: None,
        needs_reauthentication: false,
        created_at: 1,
        updated_at: 1,
    }
}

pub fn message(account_id: &str, id: &str, thread_id: &str) -> Message {
    Message {
        account_id: account_id.to_owned(),
        id: id.to_owned(),
        thread_id: thread_id.to_owned(),
        rfc_message_id: None,
        sender: "sender@example.com".to_owned(),
        recipients: String::new(),
        subject: "Subject".to_owned(),
        sent_at: 1,
        snippet: "snippet".to_owned(),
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

pub fn ensure_placeholder_labels(
    connection: &rusqlite::Connection,
    account_id: &str,
    label_ids: &[&str],
) {
    for label_id in label_ids {
        LabelRepository::ensure_placeholder(connection, account_id, label_id).unwrap();
    }
}

pub fn fail_first_call_executor(calls: Arc<AtomicUsize>, first_call_error: QueueError) -> Executor {
    Arc::new(move |_| Box::pin(fail_first_call(Arc::clone(&calls), first_call_error)))
}

async fn fail_first_call(
    calls: Arc<AtomicUsize>,
    first_call_error: QueueError,
) -> Result<(), QueueError> {
    let is_first_call = calls.fetch_add(1, Ordering::SeqCst) == 0;
    if is_first_call {
        return Err(first_call_error);
    }
    Ok(())
}

pub fn set_env(key: &str, value: impl AsRef<std::ffi::OsStr>) {
    unsafe { std::env::set_var(key, value) }
}

pub fn remove_env(key: &str) {
    unsafe { std::env::remove_var(key) }
}

pub fn displayed_reference(assigned: AssignedReference) -> DisplayedReferences {
    let mut displayed = DisplayedReferences::default();
    displayed.record(assigned);
    displayed
}

pub fn question_only(question: impl Into<String>) -> ExchangeStart {
    ExchangeStart {
        question: question.into(),
        context_reading: None,
    }
}

pub fn day_ts(year: i32, month: u32, day: u32) -> i64 {
    Utc.with_ymd_and_hms(year, month, day, 10, 0, 0)
        .single()
        .unwrap()
        .timestamp()
}

pub fn seed_accounts_and_labels(storage: &Storage) {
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

pub struct SeedEmail<'a> {
    pub account_id: &'a str,
    pub id: &'a str,
    pub sender: &'a str,
    pub recipients: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
    pub sent_at: i64,
    pub labels: &'a [&'a str],
    pub has_attachment: bool,
}

pub fn seed_email(connection: &rusqlite::Connection, email: SeedEmail<'_>) -> i64 {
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
