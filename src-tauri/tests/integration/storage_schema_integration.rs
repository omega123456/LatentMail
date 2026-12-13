use std::collections::HashSet;

use crate::support::ensure_placeholder_labels;
use latentmail_lib::storage::{
    truncate_body, Account, AccountRepository, Attachment, AttachmentRepository,
    ComposeDraftMetadata, ComposeDraftMetadataRepository, EmbeddingRepository, HtmlPresence, Label,
    LabelColor, LabelNameError, LabelRepository, Message, MessageRepository, Operation,
    OperationRepository, RetrievalRepository, SettingRepository, Storage, Thread, ThreadIdentity,
    ThreadRepository, TraversalCursor, TraversalCursorRepository, TraversalKind,
};
use latentmail_lib::storage::{
    LabelMembershipChange, LabelNameCheck, MessageBodyUpdate, MessageKey, RecipientRoles,
    RecipientRolesUpdate,
};

fn account() -> Account {
    Account {
        id: "account".into(),
        email: "mail@example.com".into(),
        display_name: "Mail".into(),
        avatar_url: None,
        history_id: Some(4),
        needs_reauthentication: false,
        created_at: 1,
        updated_at: 1,
    }
}
fn message() -> Message {
    Message {
        account_id: "account".into(),
        id: "message".into(),
        thread_id: "thread".into(),
        rfc_message_id: Some("<message>".into()),
        sender: "sender@example.com".into(),
        recipients: "recipient@example.com".into(),
        subject: "Subject".into(),
        sent_at: 1,
        snippet: "Snippet".into(),
        html_body: Some("<p>HTML</p>".into()),
        plain_body: Some("Plain".into()),
        has_attachments: true,
        is_unread: false,
        is_starred: false,
        history_id: 1,
        truncated_body: None,
        html_presence: HtmlPresence::Absent,
    }
}

fn query_plan(connection: &rusqlite::Connection, sql: &str) -> Vec<String> {
    let mut statement = connection.prepare(sql).unwrap();
    let placeholders = vec![rusqlite::types::Value::Null; statement.parameter_count()];
    statement
        .query_map(rusqlite::params_from_iter(placeholders), |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn table_columns(connection: &rusqlite::Connection, table: &str) -> Vec<(String, bool, i64)> {
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, i64>(3)? == 1,
                row.get::<_, i64>(5)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn unique_indexed_column_sets(connection: &rusqlite::Connection, table: &str) -> Vec<Vec<String>> {
    let mut index_statement = connection
        .prepare(&format!("PRAGMA index_list({table})"))
        .unwrap();
    let indexes: Vec<(String, bool)> = index_statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, i64>(2)? == 1))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    indexes
        .into_iter()
        .filter(|(_, unique)| *unique)
        .map(|(name, _)| {
            let mut column_statement = connection
                .prepare(&format!("PRAGMA index_info({name})"))
                .unwrap();
            column_statement
                .query_map([], |row| row.get::<_, String>(2))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        })
        .collect()
}

fn set_message_label(connection: &rusqlite::Connection, label_id: &str, present: bool) {
    MessageRepository::set_label_membership(
        connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        LabelMembershipChange {
            label_id: label_id,
            present: present,
        },
    )
    .unwrap();
}

fn assert_labels_round_trip(connection: &rusqlite::Connection) {
    let unread = Label {
        account_id: "account".into(),
        id: "UNREAD".into(),
        name: "Unread".into(),
        kind: "system".into(),
        color: None,
        message_count: 1,
    };
    let starred = Label {
        id: "STARRED".into(),
        name: "Starred".into(),
        ..unread.clone()
    };
    LabelRepository::upsert(connection, &unread).unwrap();
    LabelRepository::upsert(connection, &starred).unwrap();
    assert_eq!(
        LabelRepository::list(connection, "account").unwrap(),
        vec![starred, unread]
    );
}

fn assert_message_and_draft_round_trip(connection: &rusqlite::Connection) {
    assert!(MessageRepository::write_full_state(connection, &message()).unwrap());
    MessageRepository::set_recipient_roles(
        connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        RecipientRolesUpdate {
            to: "to@example.com",
            cc: "cc@example.com",
            bcc: "bcc@example.com",
            references: Some("<first> <second>"),
        },
    )
    .unwrap();
    assert_eq!(
        MessageRepository::recipient_roles(connection, "account", "message").unwrap(),
        RecipientRoles {
            to: "to@example.com".into(),
            cc: "cc@example.com".into(),
            bcc: "bcc@example.com".into(),
        }
    );
    let metadata = ComposeDraftMetadata {
        account_id: "account".into(),
        draft_id: "draft".into(),
        mode: "reply".into(),
        original_message_id: Some("message".into()),
        original_gmail_message_id: None,
        target_thread_id: Some("thread".into()),
        in_reply_to: Some("<message>".into()),
        rfc_references: Some("<message>".into()),
        boundary_version: 1,
        editable_body_fingerprint: None,
        quote_html: Some("<blockquote>quote</blockquote>".into()),
        quote_plain: Some("quote".into()),
    };
    ComposeDraftMetadataRepository::upsert(connection, &metadata).unwrap();
    assert_eq!(
        ComposeDraftMetadataRepository::get(connection, "account", "draft").unwrap(),
        Some(metadata)
    );
    ComposeDraftMetadataRepository::remove(connection, "account", "draft").unwrap();
}

fn assert_label_membership_round_trip(connection: &rusqlite::Connection) {
    set_message_label(connection, "UNREAD", true);
    set_message_label(connection, "STARRED", true);
    assert!(
        MessageRepository::get(connection, "account", "message")
            .unwrap()
            .unwrap()
            .is_unread
    );
    set_message_label(connection, "UNREAD", false);
    assert!(
        !MessageRepository::get(connection, "account", "message")
            .unwrap()
            .unwrap()
            .is_unread
    );
}

fn assert_thread_setting_and_operation_round_trip(connection: &rusqlite::Connection) {
    let thread = Thread {
        account_id: "account".into(),
        id: "thread".into(),
        subject: "Subject".into(),
        participants: "sender@example.com".into(),
        latest_at: 1,
        message_count: 1,
        is_unread: false,
        is_starred: true,
        has_attachments: true,
        has_draft: false,
        sender_identity: ThreadIdentity {
            display: "sender@example.com".into(),
            address: Some("sender@example.com".into()),
        },
        recipient_identity: None,
    };
    ThreadRepository::upsert(connection, &thread).unwrap();
    assert_eq!(
        ThreadRepository::get(connection, "account", "thread").unwrap(),
        Some(thread)
    );
    SettingRepository::set(connection, "theme", "dark").unwrap();
    assert_eq!(
        SettingRepository::get(connection, "theme")
            .unwrap()
            .as_deref(),
        Some("dark")
    );
    let operation = Operation {
        id: "operation".into(),
        account_id: "account".into(),
        lane: "interactive".into(),
        kind: "send".into(),
        entity_key: "message".into(),
        payload: "{}".into(),
        status: "queued".into(),
        attempts: 0,
        next_attempt_at: None,
        error: None,
        created_at: 1,
        updated_at: 1,
    };
    OperationRepository::upsert(connection, &operation).unwrap();
    assert_eq!(
        OperationRepository::get(connection, "operation").unwrap(),
        Some(operation)
    );
}

#[test]
fn migrations_are_idempotent_and_repositories_round_trip() {
    let mut connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    assert_eq!(
        AccountRepository::get(&connection, "account").unwrap(),
        Some(account())
    );
    assert_eq!(
        AccountRepository::list(&connection).unwrap(),
        vec![account()]
    );
    assert_labels_round_trip(&connection);
    assert_message_and_draft_round_trip(&connection);
    assert_label_membership_round_trip(&connection);
    assert_thread_setting_and_operation_round_trip(&connection);
    refinery::embed_migrations!("./migrations");
    migrations::runner().run(&mut connection).unwrap();
}

#[test]
fn html_presence_carries_three_distinguishable_states() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    let mut backfilled = message();
    backfilled.id = "backfilled".into();
    backfilled.html_body = None;
    backfilled.html_presence = HtmlPresence::NeverFetched;
    MessageRepository::write_full_state(&connection, &backfilled).unwrap();
    assert_eq!(
        MessageRepository::get(&connection, "account", "backfilled")
            .unwrap()
            .unwrap()
            .html_presence,
        HtmlPresence::NeverFetched
    );

    MessageRepository::set_body(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "backfilled",
        },
        MessageBodyUpdate {
            html_body: None,
            plain_body: Some("hi"),
            presence: HtmlPresence::Absent,
        },
    )
    .unwrap();
    let absent = MessageRepository::get(&connection, "account", "backfilled")
        .unwrap()
        .unwrap();
    assert_eq!(absent.html_presence, HtmlPresence::Absent);
    assert!(absent.html_body.is_none());

    MessageRepository::set_body(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "backfilled",
        },
        MessageBodyUpdate {
            html_body: Some("<p>hi</p>"),
            plain_body: None,
            presence: HtmlPresence::Present,
        },
    )
    .unwrap();
    let present = MessageRepository::get(&connection, "account", "backfilled")
        .unwrap()
        .unwrap();
    assert_eq!(present.html_presence, HtmlPresence::Present);
    assert_eq!(present.html_body.as_deref(), Some("<p>hi</p>"));
}

#[test]
fn truncated_body_caps_at_ten_thousand_chars_and_prefers_plain_text() {
    let long_plain = "a".repeat(12_000);
    let truncated = truncate_body(Some(&long_plain), None).unwrap();
    assert_eq!(truncated.chars().count(), 10_000);
    assert!(truncated.chars().all(|character| character == 'a'));

    let with_both = truncate_body(Some("plain wins"), Some("<p>html loses</p>")).unwrap();
    assert_eq!(with_both, "plain wins");

    let html_only = truncate_body(None, Some("<p>Hello <b>world</b></p>")).unwrap();
    assert_eq!(html_only, "Hello world");

    assert_eq!(truncate_body(None, None), None);
}

fn sample_backfill_cursor() -> TraversalCursor {
    TraversalCursor {
        account_id: "account".into(),
        kind: TraversalKind::Backfill,
        position: Some("page-token-3".into()),
        discovered_count: 500,
        persisted_count: 420,
        completed: false,
        last_advanced_at: 1_700_000_000,
        resumed: true,
    }
}

fn sample_reconciliation_cursor() -> TraversalCursor {
    TraversalCursor {
        account_id: "account".into(),
        kind: TraversalKind::Reconciliation,
        position: Some("universe".into()),
        discovered_count: 10,
        persisted_count: 10,
        completed: false,
        last_advanced_at: 1_700_000_001,
        resumed: false,
    }
}

fn assert_independent_cursor_deletion(connection: &rusqlite::Connection) {
    TraversalCursorRepository::delete(connection, "account", TraversalKind::Backfill).unwrap();
    assert!(
        TraversalCursorRepository::get(connection, "account", TraversalKind::Backfill)
            .unwrap()
            .is_none()
    );
    assert!(
        TraversalCursorRepository::get(connection, "account", TraversalKind::Reconciliation)
            .unwrap()
            .is_some()
    );
    TraversalCursorRepository::delete(connection, "account", TraversalKind::Reconciliation)
        .unwrap();
    assert!(
        TraversalCursorRepository::get(connection, "account", TraversalKind::Reconciliation)
            .unwrap()
            .is_none()
    );
}

#[test]
fn traversal_cursor_round_trips_and_survives_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mail.sqlite");
    {
        let storage = Storage::open(&path).unwrap();
        let connection = storage.connection().unwrap();
        AccountRepository::upsert(&connection, &account()).unwrap();
        TraversalCursorRepository::upsert(&connection, &sample_backfill_cursor()).unwrap();
    }
    let storage = Storage::open(&path).unwrap();
    let connection = storage.connection().unwrap();
    let cursor = TraversalCursorRepository::get(&connection, "account", TraversalKind::Backfill)
        .unwrap()
        .unwrap();
    assert_eq!(cursor.kind, TraversalKind::Backfill);
    assert_eq!(cursor.position.as_deref(), Some("page-token-3"));
    assert_eq!(cursor.discovered_count, 500);
    assert_eq!(cursor.persisted_count, 420);
    assert!(!cursor.completed);
    assert!(cursor.resumed, "the resumed flag must round-trip too");

    TraversalCursorRepository::upsert(
        &connection,
        &TraversalCursor {
            completed: true,
            position: Some("page-token-4".into()),
            ..cursor.clone()
        },
    )
    .unwrap();
    let updated = TraversalCursorRepository::get(&connection, "account", TraversalKind::Backfill)
        .unwrap()
        .unwrap();
    assert!(updated.completed);
    assert_eq!(updated.position.as_deref(), Some("page-token-4"));

    TraversalCursorRepository::upsert(&connection, &sample_reconciliation_cursor()).unwrap();
    let backfill_after_reconciliation_write =
        TraversalCursorRepository::get(&connection, "account", TraversalKind::Backfill)
            .unwrap()
            .unwrap();
    assert_eq!(
        backfill_after_reconciliation_write, updated,
        "writing a reconciliation cursor must not touch the backfill cursor's row"
    );
    let reconciliation =
        TraversalCursorRepository::get(&connection, "account", TraversalKind::Reconciliation)
            .unwrap()
            .unwrap();
    assert_eq!(reconciliation.position.as_deref(), Some("universe"));
    assert_eq!(reconciliation.discovered_count, 10);

    assert_independent_cursor_deletion(&connection);
}

#[test]
fn bulk_membership_overwrite_keeps_denormalised_flags_consistent() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    ensure_placeholder_labels(
        &connection,
        "account",
        &["UNREAD", "STARRED", "INBOX", "TRASH"],
    );
    let mut starting = message();
    starting.is_unread = true;
    starting.is_starred = true;
    MessageRepository::write_full_state(&connection, &starting).unwrap();
    for label_id in ["UNREAD", "STARRED", "INBOX"] {
        set_message_label(&connection, label_id, true);
    }

    MessageRepository::overwrite_membership(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        &["TRASH".to_owned()],
    )
    .unwrap();

    let refreshed = MessageRepository::get(&connection, "account", "message")
        .unwrap()
        .unwrap();
    assert!(!refreshed.is_unread, "UNREAD membership was removed");
    assert!(!refreshed.is_starred, "STARRED membership was removed");
    let labels = MessageRepository::label_ids(&connection, "account", "message").unwrap();
    assert_eq!(labels, vec!["TRASH".to_owned()]);

    ThreadRepository::recompute(&connection, "account", "thread").unwrap();
    let thread = ThreadRepository::get(&connection, "account", "thread")
        .unwrap()
        .unwrap();
    assert!(!thread.is_unread);
    assert!(!thread.is_starred);
}

#[test]
fn label_row_replacement_rewrites_membership_and_leaves_the_row_flags_to_its_writer() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    ensure_placeholder_labels(&connection, "account", &["UNREAD", "INBOX", "TRASH"]);
    let mut unread = message();
    unread.is_unread = true;
    MessageRepository::write_full_state(&connection, &unread).unwrap();
    for label_id in ["UNREAD", "INBOX"] {
        set_message_label(&connection, label_id, true);
    }

    MessageRepository::replace_label_rows(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        &["INBOX".to_owned(), "TRASH".to_owned()],
    )
    .unwrap();

    let labels = MessageRepository::label_ids(&connection, "account", "message").unwrap();
    assert_eq!(labels, vec!["INBOX".to_owned(), "TRASH".to_owned()]);
    let stored = MessageRepository::get(&connection, "account", "message")
        .unwrap()
        .unwrap();
    assert!(stored.is_unread);
}

#[test]
fn deleting_many_messages_reports_each_touched_thread_once() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    let placements = [
        ("first", "thread-a"),
        ("second", "thread-a"),
        ("third", "thread-b"),
    ];
    for (message_id, thread_id) in placements {
        let mut placed = message();
        placed.id = message_id.into();
        placed.thread_id = thread_id.into();
        MessageRepository::write_full_state(&connection, &placed).unwrap();
    }
    let doomed = ["first", "second", "third", "absent"].map(String::from);

    let threads = MessageRepository::delete_many(&connection, "account", &doomed).unwrap();

    let expected: HashSet<String> = ["thread-a", "thread-b"].map(String::from).into();
    assert_eq!(threads, expected);
    for message_id in ["first", "second", "third"] {
        let remaining = MessageRepository::get(&connection, "account", message_id).unwrap();
        assert!(remaining.is_none());
    }
}

fn indexed_labels(connection: &rusqlite::Connection, thread_id: &str) -> Vec<(String, i64)> {
    let mut statement = connection
        .prepare(
            "SELECT label_id,latest_at FROM thread_labels WHERE account_id='account' AND thread_id=?1 ORDER BY label_id",
        )
        .unwrap();
    statement
        .query_map([thread_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

#[test]
fn thread_label_index_tracks_membership_through_recompute() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    ensure_placeholder_labels(&connection, "account", &["INBOX", "UNREAD", "TRASH"]);
    let mut stored = message();
    stored.sent_at = 4_100;
    MessageRepository::write_full_state(&connection, &stored).unwrap();
    set_message_label(&connection, "INBOX", true);
    set_message_label(&connection, "UNREAD", true);
    ThreadRepository::recompute(&connection, "account", "thread").unwrap();
    assert_eq!(
        indexed_labels(&connection, "thread"),
        vec![("INBOX".to_owned(), 4_100), ("UNREAD".to_owned(), 4_100)],
        "the index carries the thread's sort key alongside every label it holds"
    );

    MessageRepository::overwrite_membership(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        &["TRASH".to_owned()],
    )
    .unwrap();
    ThreadRepository::recompute(&connection, "account", "thread").unwrap();
    assert_eq!(
        indexed_labels(&connection, "thread"),
        vec![("TRASH".to_owned(), 4_100)],
        "labels the message no longer carries leave the index"
    );

    MessageRepository::delete(&connection, "account", "message").unwrap();
    ThreadRepository::recompute(&connection, "account", "thread").unwrap();
    assert!(
        ThreadRepository::get(&connection, "account", "thread")
            .unwrap()
            .is_none(),
        "a thread with no messages left is removed"
    );
    assert!(
        indexed_labels(&connection, "thread").is_empty(),
        "and the cascade takes its index rows with it"
    );
}

#[test]
fn all_ids_returns_every_locally_stored_message_id() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    let mut second = message();
    second.id = "message-2".into();
    MessageRepository::write_full_state(&connection, &message()).unwrap();
    MessageRepository::write_full_state(&connection, &second).unwrap();

    let ids = MessageRepository::all_ids(&connection, "account").unwrap();
    assert_eq!(ids, vec!["message".to_owned(), "message-2".to_owned()]);
}

#[test]
fn missing_ids_batches_primary_key_lookups_and_deduplicates_candidates() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    for id in ["id-0", "id-500"] {
        let stored = Message {
            id: id.into(),
            ..message()
        };
        MessageRepository::write_full_state(&connection, &stored).unwrap();
    }
    let mut candidates: Vec<String> = (0..=500).map(|id| format!("id-{id}")).collect();
    candidates.push("id-1".into());

    let missing = MessageRepository::missing_ids(&connection, "account", candidates).unwrap();

    assert_eq!(missing.len(), 499);
    assert_eq!(missing.first().map(String::as_str), Some("id-1"));
    assert_eq!(missing.last().map(String::as_str), Some("id-499"));
}

fn plan_has(plan: &[String], needle: &str) -> bool {
    plan.iter().any(|step| step.contains(needle))
}

fn temp_btree_count(plan: &[String]) -> usize {
    plan.iter()
        .filter(|step| step.contains("TEMP B-TREE"))
        .count()
}

fn assert_thread_and_reconciliation_plans(connection: &rusqlite::Connection) {
    let thread_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT id FROM threads WHERE account_id='account' ORDER BY latest_at DESC,id DESC LIMIT 51",
    );
    assert!(plan_has(&thread_plan, "threads_by_latest"));
    assert!(!plan_has(&thread_plan, "TEMP B-TREE"));

    let cursor_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT id FROM threads WHERE account_id='account' AND (latest_at,id)<(10,'thread') ORDER BY latest_at DESC,id DESC LIMIT 51",
    );
    assert!(plan_has(&cursor_plan, "threads_by_latest"));
    assert!(!plan_has(&cursor_plan, "TEMP B-TREE"));

    let backward_cursor_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT id FROM threads WHERE account_id='account' AND (latest_at,id)>(10,'thread') ORDER BY latest_at ASC,id ASC LIMIT 51",
    );
    assert!(plan_has(
        &backward_cursor_plan,
        "threads_by_latest (account_id=? AND (latest_at,id)>(?,?))"
    ));
    assert!(!plan_has(&backward_cursor_plan, "TEMP B-TREE"));

    let reconciliation_new_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT r.message_id FROM reconcile_remote_messages r LEFT JOIN messages m ON m.account_id=r.account_id AND m.id=r.message_id WHERE r.account_id=?1 AND m.id IS NULL AND r.message_id>COALESCE(?2,'') ORDER BY r.message_id LIMIT ?3",
    );
    assert!(plan_has(
        &reconciliation_new_plan,
        "PRIMARY KEY (account_id=? AND message_id>?)"
    ));
    assert!(!plan_has(&reconciliation_new_plan, "TEMP B-TREE"));

    let reconciliation_absent_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT m.id FROM messages m LEFT JOIN reconcile_remote_messages r ON r.account_id=m.account_id AND r.message_id=m.id WHERE m.account_id=?1 AND r.message_id IS NULL AND m.id>COALESCE(?2,'') ORDER BY m.id LIMIT ?3",
    );
    assert!(plan_has(
        &reconciliation_absent_plan,
        "sqlite_autoindex_messages_1 (account_id=? AND id>?)"
    ));
    assert!(!plan_has(&reconciliation_absent_plan, "TEMP B-TREE"));

    let reconciliation_membership_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT r.message_id FROM reconcile_remote_messages r JOIN messages m ON m.account_id=r.account_id AND m.id=r.message_id WHERE r.account_id=?1 AND r.message_id>COALESCE(?2,'') AND (EXISTS (SELECT 1 FROM reconcile_remote_labels l WHERE l.account_id=r.account_id AND l.message_id=r.message_id AND NOT EXISTS (SELECT 1 FROM message_labels ml WHERE ml.account_id=l.account_id AND ml.message_id=l.message_id AND ml.label_id=l.label_id)) OR EXISTS (SELECT 1 FROM message_labels ml WHERE ml.account_id=r.account_id AND ml.message_id=r.message_id AND NOT EXISTS (SELECT 1 FROM reconcile_remote_labels l WHERE l.account_id=ml.account_id AND l.message_id=ml.message_id AND l.label_id=ml.label_id))) ORDER BY r.message_id LIMIT ?3",
    );
    assert!(plan_has(
        &reconciliation_membership_plan,
        "PRIMARY KEY (account_id=? AND message_id>?)"
    ));
    assert!(plan_has(&reconciliation_membership_plan, "label_id=?"));
    assert!(!plan_has(&reconciliation_membership_plan, "TEMP B-TREE"));

    let reconciliation_universe_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT message_id FROM reconcile_remote_messages WHERE account_id=?1 AND message_id>COALESCE(?2,'') ORDER BY message_id LIMIT ?3",
    );
    assert!(plan_has(
        &reconciliation_universe_plan,
        "PRIMARY KEY (account_id=? AND message_id>?)"
    ));
    assert!(!plan_has(&reconciliation_universe_plan, "TEMP B-TREE"));
}

fn assert_labelled_thread_plans(connection: &rusqlite::Connection) {
    let labelled_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.id FROM thread_labels tl CROSS JOIN threads t ON t.account_id=tl.account_id AND t.id=tl.thread_id WHERE tl.account_id='account' AND tl.label_id='INBOX' ORDER BY tl.latest_at DESC,tl.thread_id DESC LIMIT 51",
    );
    assert!(plan_has(&labelled_plan, "SEARCH tl USING PRIMARY KEY"));
    assert!(!plan_has(&labelled_plan, "TEMP B-TREE"));
    assert!(!plan_has(&labelled_plan, "SCAN"));

    let labelled_cursor_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.id FROM thread_labels tl CROSS JOIN threads t ON t.account_id=tl.account_id AND t.id=tl.thread_id WHERE tl.account_id='account' AND tl.label_id='INBOX' AND (tl.latest_at,tl.thread_id)<(10,'thread') ORDER BY tl.latest_at DESC,tl.thread_id DESC LIMIT 51",
    );
    assert!(plan_has(
        &labelled_cursor_plan,
        "(latest_at,thread_id)<(?,?)"
    ));
    assert!(!plan_has(&labelled_cursor_plan, "TEMP B-TREE"));

    let unread_count_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT tl.label_id,COUNT(*) FROM threads t CROSS JOIN thread_labels tl ON tl.account_id=t.account_id AND tl.thread_id=t.id WHERE t.account_id='account' AND t.is_unread=1 GROUP BY tl.label_id",
    );
    assert!(plan_has(
        &unread_count_plan,
        "SEARCH t USING INDEX threads_unread"
    ));
    assert!(plan_has(
        &unread_count_plan,
        "COVERING INDEX thread_labels_by_thread"
    ));
    assert!(!plan_has(&unread_count_plan, "SCAN"));

    let thread_cascade_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN DELETE FROM thread_labels WHERE account_id='account' AND thread_id='thread'",
    );
    assert!(plan_has(&thread_cascade_plan, "thread_labels_by_thread"));

    let labelled_listing_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.account_id,t.id,t.subject,t.participants,tl.latest_at,t.message_count,t.is_unread,t.is_starred,t.has_attachments,t.has_draft,t.sender_identity,t.recipient_identity,COALESCE((SELECT m2.snippet FROM messages m2 WHERE m2.account_id=t.account_id AND m2.thread_id=t.id ORDER BY m2.sent_at DESC,m2.id DESC LIMIT 1),'') FROM thread_labels tl CROSS JOIN threads t ON t.account_id=tl.account_id AND t.id=tl.thread_id WHERE tl.account_id=?1 AND tl.label_id=?2 ORDER BY tl.latest_at DESC,tl.thread_id DESC LIMIT ?5",
    );
    assert!(plan_has(
        &labelled_listing_plan,
        "SEARCH tl USING PRIMARY KEY (account_id=? AND label_id=?)"
    ));
    assert!(plan_has(
        &labelled_listing_plan,
        "SEARCH m2 USING INDEX messages_by_thread"
    ));
    assert!(!plan_has(&labelled_listing_plan, "TEMP B-TREE"));
    assert!(!plan_has(&labelled_listing_plan, "SCAN"));
}

fn assert_embedding_plans(connection: &rusqlite::Connection) {
    let embedding_backlog_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT m.seq,m.sender,m.recipients,m.subject,m.plain_body,m.html_body,m.truncated_body FROM messages m WHERE m.seq IN (SELECT k.seq FROM messages k WHERE k.account_id=?1 AND NOT EXISTS (SELECT 1 FROM message_embeddings e WHERE e.account_id=k.account_id AND e.message_seq=k.seq) AND NOT EXISTS (SELECT 1 FROM message_labels l WHERE l.account_id=k.account_id AND l.message_id=k.id AND l.label_id IN ('TRASH','SPAM','DRAFT')) LIMIT ?2)",
    );
    assert!(
        plan_has(
            &embedding_backlog_plan,
            "SEARCH k USING COVERING INDEX sqlite_autoindex_messages_1 (account_id=?)"
        ),
        "the embedding backlog must pick candidate rows from a covering index, never by scanning the message bodies"
    );
    assert!(plan_has(
        &embedding_backlog_plan,
        "SEARCH e USING COVERING INDEX message_embeddings_by_account_message (account_id=? AND message_seq=?)"
    ));
    assert!(plan_has(
        &embedding_backlog_plan,
        "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)"
    ));
    assert!(!plan_has(&embedding_backlog_plan, "SCAN m"));
    assert!(!plan_has(&embedding_backlog_plan, "SCAN k"));
    assert!(!plan_has(&embedding_backlog_plan, "TEMP B-TREE"));

    let embedding_total_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT (SELECT COUNT(*) FROM messages WHERE account_id=?1)-(SELECT COUNT(DISTINCT message_id) FROM message_labels WHERE account_id=?1 AND label_id IN ('TRASH','SPAM','DRAFT'))",
    );
    assert!(
        embedding_total_plan
            .iter()
            .any(|step| step.contains("SEARCH messages USING COVERING INDEX")
                && step.contains("(account_id=?)")),
        "the eligible-message count must stay one covering range scan over the account"
    );
    assert!(plan_has(
        &embedding_total_plan,
        "SEARCH message_labels USING COVERING INDEX sqlite_autoindex_message_labels_1 (account_id=?)"
    ));
    assert!(
        !plan_has(&embedding_total_plan, "TEMP B-TREE"),
        "the eligible-message count must read message_id in index order so DISTINCT needs no sort"
    );

    let embedding_seq_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT m.seq FROM messages m WHERE m.account_id='account' AND NOT EXISTS (SELECT 1 FROM message_embeddings e WHERE e.account_id=m.account_id AND e.message_seq=m.seq) AND NOT EXISTS (SELECT 1 FROM message_labels l WHERE l.account_id=m.account_id AND l.message_id=m.id AND l.label_id IN ('TRASH','SPAM','DRAFT')) LIMIT 64",
    );
    assert!(plan_has(
        &embedding_seq_plan,
        "message_embeddings_by_account_message"
    ));
    assert!(!plan_has(&embedding_seq_plan, "TEMP B-TREE"));

    for sql in [
        "EXPLAIN QUERY PLAN SELECT COUNT(DISTINCT message_seq) FROM message_embeddings WHERE account_id='account'",
        "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM message_embeddings WHERE account_id='account'",
    ] {
        let count_plan = query_plan(connection, sql);
        assert!(plan_has(&count_plan, "message_embeddings_by_account_message"));
        assert!(!plan_has(&count_plan, "TEMP B-TREE"));
    }
}

fn assert_message_and_operation_plans(connection: &rusqlite::Connection) {
    let label_index_write_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN INSERT INTO thread_labels (account_id,label_id,thread_id,latest_at) SELECT ?1,CASE WHEN EXISTS (SELECT 1 FROM message_labels x WHERE x.account_id=?1 AND x.message_id=m.id AND x.label_id='TRASH') THEN 'TRASH' WHEN EXISTS (SELECT 1 FROM message_labels x WHERE x.account_id=?1 AND x.message_id=m.id AND x.label_id='SPAM') THEN 'SPAM' ELSE ml.label_id END,?2,MAX(m.sent_at) FROM messages m CROSS JOIN message_labels ml ON ml.account_id=m.account_id AND ml.message_id=m.id WHERE m.account_id=?1 AND m.thread_id=?2 GROUP BY 2",
    );
    assert!(plan_has(
        &label_index_write_plan,
        "SEARCH m USING COVERING INDEX messages_by_thread (account_id=? AND thread_id=?)"
    ));
    assert!(plan_has(
        &label_index_write_plan,
        "SEARCH x USING COVERING INDEX sqlite_autoindex_message_labels_1 (account_id=? AND message_id=? AND label_id=?)"
    ));
    assert!(
        !plan_has(&label_index_write_plan, "MATERIALIZE") && !plan_has(&label_index_write_plan, "SCAN"),
        "the per-thread label index write must stay driven by messages_by_thread, never materialise a per-account aggregate"
    );

    let message_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT snippet FROM messages WHERE account_id='account' AND thread_id='thread' ORDER BY sent_at DESC,id DESC LIMIT 1",
    );
    assert!(plan_has(&message_plan, "messages_by_thread"));
    assert!(!plan_has(&message_plan, "TEMP B-TREE"));

    let visible_count_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT m.thread_id,COUNT(*) FROM messages m WHERE m.account_id='account' AND m.thread_id IN ('thread-1','thread-2') AND NOT EXISTS (SELECT 1 FROM message_labels ml WHERE ml.account_id=m.account_id AND ml.message_id=m.id AND ml.label_id IN ('TRASH','SPAM')) GROUP BY m.thread_id",
    );
    assert!(plan_has(
        &visible_count_plan,
        "COVERING INDEX messages_by_thread"
    ));
    assert!(plan_has(
        &visible_count_plan,
        "COVERING INDEX sqlite_autoindex_message_labels_1"
    ));
    assert!(!plan_has(&visible_count_plan, "SCAN m"));
    assert!(!plan_has(&visible_count_plan, "SCAN ml"));
    assert!(!plan_has(&visible_count_plan, "TEMP B-TREE"));

    assert!(plan_has(
        &query_plan(
            connection,
            "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE account_id='account' AND draft_id='draft'",
        ),
        "messages_by_draft"
    ));
    let conversation_messages_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE account_id='account' AND thread_id='thread' ORDER BY sent_at",
    );
    assert!(plan_has(&conversation_messages_plan, "messages_by_thread"));
    assert!(!plan_has(&conversation_messages_plan, "TEMP B-TREE"));

    assert!(plan_has(
        &query_plan(
            connection,
            "EXPLAIN QUERY PLAN SELECT address FROM contacts WHERE account_id='account' AND address LIKE 'a%'",
        ),
        "contacts_lookup"
    ));
}

fn assert_operation_and_search_plans(connection: &rusqlite::Connection) {
    assert_operation_plans(connection);
    assert_message_history_index_is_gone(connection);
    assert_search_text_term_plans(connection);
    assert_search_predicate_plans(connection);
}

fn assert_operation_plans(connection: &rusqlite::Connection) {
    let operation_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT id FROM operations WHERE kind IN ('send','draft') AND status='queued' ORDER BY created_at",
    );
    assert!(plan_has(&operation_plan, "operations_queued_durable"));
    assert!(!plan_has(&operation_plan, "TEMP B-TREE"));

    assert!(plan_has(
        &query_plan(
            connection,
            "EXPLAIN QUERY PLAN UPDATE operations SET status='queued' WHERE kind='draft' AND status='active'",
        ),
        "operations_active_drafts"
    ));
    assert!(plan_has(
        &query_plan(
            connection,
            "EXPLAIN QUERY PLAN SELECT id FROM operations WHERE account_id='account'",
        ),
        "operations_by_account"
    ));
    let failed_durable_scoped_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT id FROM operations WHERE kind IN ('send','draft') AND status='failed' AND account_id='account' ORDER BY created_at",
    );
    assert!(plan_has(
        &failed_durable_scoped_plan,
        "operations_failed_durable"
    ));
    assert!(!plan_has(&failed_durable_scoped_plan, "TEMP B-TREE"));
}

fn assert_message_history_index_is_gone(connection: &rusqlite::Connection) {
    let mut statement = connection.prepare("PRAGMA index_list(messages)").unwrap();
    let message_indexes = statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(!message_indexes
        .iter()
        .any(|name| name == "messages_by_history"));
}

fn assert_search_text_term_plans(connection: &rusqlite::Connection) {
    let search_text_term_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.id FROM message_search JOIN messages m ON m.seq=message_search.rowid JOIN threads t ON t.account_id=m.account_id AND t.id=m.thread_id WHERE message_search MATCH 'x' AND m.account_id='account' GROUP BY t.id ORDER BY t.latest_at DESC, t.id DESC LIMIT 51",
    );
    assert!(plan_has(
        &search_text_term_plan,
        "SCAN message_search VIRTUAL TABLE INDEX 0:M4"
    ));
    assert_eq!(temp_btree_count(&search_text_term_plan), 2);
    let backward_search_text_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.id FROM message_search JOIN messages m ON m.seq=message_search.rowid JOIN threads t ON t.account_id=m.account_id AND t.id=m.thread_id WHERE message_search MATCH 'x' AND m.account_id='account' AND (t.latest_at,t.id)>(1,'t') GROUP BY t.id ORDER BY t.latest_at ASC, t.id ASC LIMIT 51",
    );
    assert_eq!(temp_btree_count(&backward_search_text_plan), 2);
}

fn assert_search_predicate_plans(connection: &rusqlite::Connection) {
    let search_predicate_only_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.id FROM threads t WHERE t.account_id='account' AND EXISTS(SELECT 1 FROM messages m WHERE m.account_id=t.account_id AND m.thread_id=t.id AND m.is_unread=1) ORDER BY t.latest_at DESC, t.id DESC LIMIT 51",
    );
    assert!(plan_has(
        &search_predicate_only_plan,
        "SEARCH t USING COVERING INDEX threads_by_latest (account_id=?)"
    ));
    assert!(plan_has(
        &search_predicate_only_plan,
        "SEARCH m USING INDEX messages_by_thread"
    ));
    assert!(!plan_has(&search_predicate_only_plan, "TEMP B-TREE"));

    let search_predicate_cursor_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.id FROM threads t WHERE t.account_id='account' AND (t.latest_at,t.id)<(1,'t') AND EXISTS(SELECT 1 FROM messages m WHERE m.account_id=t.account_id AND m.thread_id=t.id AND m.is_unread=1) ORDER BY t.latest_at DESC, t.id DESC LIMIT 51",
    );
    assert!(plan_has(
        &search_predicate_cursor_plan,
        "SEARCH t USING COVERING INDEX threads_by_latest (account_id=? AND (latest_at,id)<(?,?))"
    ));
    assert!(!plan_has(&search_predicate_cursor_plan, "TEMP B-TREE"));

    let backward_search_predicate_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT t.id FROM threads t WHERE t.account_id='account' AND (t.latest_at,t.id)>(1,'t') AND EXISTS(SELECT 1 FROM messages m WHERE m.account_id=t.account_id AND m.thread_id=t.id AND m.is_unread=1) ORDER BY t.latest_at ASC, t.id ASC LIMIT 51",
    );
    assert!(plan_has(
        &backward_search_predicate_plan,
        "threads_by_latest (account_id=? AND (latest_at,id)>(?,?))"
    ));
    assert!(!plan_has(&backward_search_predicate_plan, "TEMP B-TREE"));
}

fn assert_vector_retrieval_plans(connection: &rusqlite::Connection) {
    AccountRepository::upsert(connection, &account()).unwrap();
    EmbeddingRepository::create(connection, "account", 2).unwrap();
    let table = EmbeddingRepository::table_name(1);
    let candidate_plan = query_plan(
        connection,
        &format!(
            "EXPLAIN QUERY PLAN {}",
            RetrievalRepository::candidate_sql(&table, false)
        ),
    );
    assert!(
        plan_has(&candidate_plan, "SCAN v VIRTUAL TABLE"),
        "the assistant's candidate read must drive from the vector table's nearest-neighbour search"
    );
    assert!(plan_has(
        &candidate_plan,
        "SEARCH e USING INTEGER PRIMARY KEY (rowid=?)"
    ));
    assert!(plan_has(
        &candidate_plan,
        "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)"
    ));
    assert!(!plan_has(&candidate_plan, "SCAN e"));
    assert!(!plan_has(&candidate_plan, "SCAN m"));
    assert!(!plan_has(&candidate_plan, "TEMP B-TREE"));
    assert_filtered_candidate_plan(connection, &table);
    assert_citation_sources_plan(connection);
}

fn assert_filtered_candidate_plan(connection: &rusqlite::Connection, table: &str) {
    let filtered_plan = query_plan(
        connection,
        &format!(
            "EXPLAIN QUERY PLAN {}",
            RetrievalRepository::candidate_sql(table, true)
        ),
    );
    assert!(
        plan_has(&filtered_plan, "SCAN v VIRTUAL TABLE"),
        "the filtered candidate read must still drive from the vector search"
    );
    assert!(
        plan_has(&filtered_plan, "LIST SUBQUERY"),
        "the filters must reach the vector search as a rowid list, not run after it"
    );
    assert!(plan_has(
        &filtered_plan,
        "SEARCH f USING INTEGER PRIMARY KEY (rowid=?)"
    ));
    assert!(plan_has(
        &filtered_plan,
        "SEARCH ml USING COVERING INDEX sqlite_autoindex_message_labels_1 (account_id=? AND message_id=?)"
    ));
    assert!(!plan_has(&filtered_plan, "SCAN f"));
    assert!(!plan_has(&filtered_plan, "SCAN ml"));
    assert!(!plan_has(&filtered_plan, "TEMP B-TREE"));
}

fn assert_citation_sources_plan(connection: &rusqlite::Connection) {
    let sources_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT m.seq,m.id,m.thread_id,m.sender,m.recipients,m.subject,m.sent_at,m.plain_body,m.html_body,m.truncated_body FROM json_each(?2) r CROSS JOIN messages m ON m.seq=r.value WHERE m.account_id=?1",
    );
    assert!(
        plan_has(
            &sources_plan,
            "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)"
        ),
        "citation sources must be one batched rowid lookup, not a query per passage"
    );
    assert!(!plan_has(&sources_plan, "SCAN m "));
    assert!(!plan_has(&sources_plan, "TEMP B-TREE"));
}

fn assert_ai_message_search_plans(connection: &rusqlite::Connection) {
    let text_message_search_newest = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT m.account_id,m.id,m.thread_id,m.rfc_message_id,m.sender,m.recipients,m.subject,m.sent_at,m.snippet,m.html_body,m.plain_body,m.has_attachments,m.is_unread,m.is_starred,m.history_id,m.truncated_body,m.html_presence,(SELECT COUNT(*) FROM message_attachments a WHERE a.account_id=m.account_id AND a.message_id=m.id) FROM message_search CROSS JOIN messages m ON m.seq=message_search.rowid WHERE message_search MATCH 'invoice' AND m.account_id='account' ORDER BY m.sent_at DESC,m.seq DESC LIMIT 10 OFFSET 0",
    );
    assert!(plan_has(
        &text_message_search_newest,
        "SCAN message_search VIRTUAL TABLE INDEX 0:M4"
    ));
    assert!(plan_has(
        &text_message_search_newest,
        "SEARCH m USING INTEGER PRIMARY KEY (rowid=?)"
    ));
    assert_eq!(temp_btree_count(&text_message_search_newest), 1);

    let text_message_search_oldest = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT m.account_id,m.id FROM message_search CROSS JOIN messages m ON m.seq=message_search.rowid WHERE message_search MATCH 'invoice' AND m.account_id='account' ORDER BY m.sent_at ASC,m.seq ASC LIMIT 10 OFFSET 0",
    );
    assert!(plan_has(
        &text_message_search_oldest,
        "SCAN message_search VIRTUAL TABLE INDEX 0:M4"
    ));
    assert_eq!(temp_btree_count(&text_message_search_oldest), 1);

    for order in ["DESC", "ASC"] {
        let filter_only_plan = query_plan(
            connection,
            &format!(
                "EXPLAIN QUERY PLAN SELECT m.account_id,m.id,(SELECT COUNT(*) FROM message_attachments a WHERE a.account_id=m.account_id AND a.message_id=m.id) FROM messages m WHERE m.account_id='account' AND m.is_unread=1 ORDER BY m.sent_at {order},m.seq {order} LIMIT 10 OFFSET 0"
            ),
        );
        assert!(plan_has(
            &filter_only_plan,
            "SEARCH m USING INDEX messages_by_sent_at (account_id=?)"
        ));
        assert!(!plan_has(&filter_only_plan, "SCAN m"));
        assert_eq!(temp_btree_count(&filter_only_plan), 0);
    }
}

fn assert_ai_count_and_contact_plans(connection: &rusqlite::Connection) {
    let text_count_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT COUNT(*),MIN(m.sent_at),MAX(m.sent_at) FROM message_search CROSS JOIN messages m ON m.seq=message_search.rowid WHERE message_search MATCH 'invoice' AND m.account_id='account'",
    );
    assert!(plan_has(
        &text_count_plan,
        "SCAN message_search VIRTUAL TABLE INDEX 0:M4"
    ));
    assert_eq!(temp_btree_count(&text_count_plan), 0);

    let filter_count_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT COUNT(*),MIN(m.sent_at),MAX(m.sent_at) FROM messages m WHERE m.account_id='account' AND m.is_unread=1",
    );
    assert!(
        filter_count_plan
            .iter()
            .any(|step| step.contains("SEARCH m USING") && step.contains("(account_id=?)")),
        "filter-only message count must stay on an account-prefixed index: {filter_count_plan:?}"
    );
    assert!(!plan_has(&filter_count_plan, "SCAN m"));
    assert_eq!(temp_btree_count(&filter_count_plan), 0);

    let message_overview_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT (SELECT COUNT(*) FROM messages WHERE account_id=?1),(SELECT sent_at FROM messages WHERE account_id=?1 ORDER BY sent_at ASC LIMIT 1),(SELECT sent_at FROM messages WHERE account_id=?1 ORDER BY sent_at DESC LIMIT 1)",
    );
    assert!(plan_has(
        &message_overview_plan,
        "SEARCH messages USING COVERING INDEX messages_by_sent_at (account_id=?)"
    ));
    assert!(!plan_has(&message_overview_plan, "SCAN messages"));
    assert_eq!(temp_btree_count(&message_overview_plan), 0);

    let thread_count_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM threads WHERE account_id=?1",
    );
    assert!(
        thread_count_plan
            .iter()
            .any(|step| step.contains("SEARCH threads USING COVERING INDEX")
                && step.contains("(account_id=?)")),
        "thread count must stay on an account-prefixed covering index: {thread_count_plan:?}"
    );
    assert!(!plan_has(&thread_count_plan, "SCAN threads"));
    assert_eq!(temp_btree_count(&thread_count_plan), 0);

    let contact_name_plan = query_plan(
        connection,
        "EXPLAIN QUERY PLAN SELECT account_id,address,display_name,frequency,last_seen_at FROM contacts INDEXED BY contacts_lookup WHERE account_id=?1 AND (address LIKE ?2 ESCAPE '\\' OR display_name LIKE ?3 ESCAPE '\\') ORDER BY frequency DESC,last_seen_at DESC,address ASC LIMIT 10",
    );
    assert!(plan_has(
        &contact_name_plan,
        "SEARCH contacts USING INDEX contacts_lookup (account_id=?)"
    ));
    assert!(!plan_has(&contact_name_plan, "SCAN contacts"));
    assert_eq!(temp_btree_count(&contact_name_plan), 1);
}

fn assert_ai_tool_read_plans(connection: &rusqlite::Connection) {
    assert_ai_message_search_plans(connection);
    assert_ai_count_and_contact_plans(connection);
}

#[test]
fn hot_queries_use_their_purpose_built_indexes_without_avoidable_sorts() {
    let connection = Storage::in_memory().unwrap();
    assert_thread_and_reconciliation_plans(&connection);
    assert_labelled_thread_plans(&connection);
    assert_embedding_plans(&connection);
    assert_message_and_operation_plans(&connection);
    assert_operation_and_search_plans(&connection);
    assert_vector_retrieval_plans(&connection);
    assert_ai_tool_read_plans(&connection);
}

fn assert_rowid_table_key(connection: &rusqlite::Connection, table: &str, former_key: &[&str]) {
    let columns = table_columns(connection, table);
    let (first_name, _, first_pk) = &columns[0];
    assert_eq!(first_name, "seq", "{table}'s first column must be seq");
    assert_eq!(*first_pk, 1, "{table}.seq must be the table's primary key");
    for column in former_key {
        let (_, not_null, pk) = columns
            .iter()
            .find(|(name, _, _)| name == column)
            .unwrap_or_else(|| panic!("{table} lost its former key column {column}"));
        assert!(*not_null, "{table}.{column} must stay NOT NULL");
        assert_eq!(*pk, 0, "{table}.{column} must no longer be the primary key");
    }
    let expected: Vec<String> = former_key
        .iter()
        .map(|column| (*column).to_owned())
        .collect();
    let unique_sets = unique_indexed_column_sets(connection, table);
    assert!(
        unique_sets.iter().any(|set| set == &expected),
        "{table} must retain {former_key:?} as a UNIQUE constraint"
    );
}

#[test]
fn every_rowid_table_carries_a_leading_autoincrement_seq_and_its_former_key_as_a_unique_constraint()
{
    let connection = Storage::in_memory().unwrap();
    let tables: &[(&str, &[&str])] = &[
        ("accounts", &["id"]),
        ("settings", &["key"]),
        ("operations", &["id"]),
        ("avatar_cache", &["cache_key"]),
        ("labels", &["account_id", "id"]),
        ("messages", &["account_id", "id"]),
        ("message_labels", &["account_id", "message_id", "label_id"]),
        ("threads", &["account_id", "id"]),
        (
            "message_inline_parts",
            &["account_id", "message_id", "content_id"],
        ),
        ("traversal_cursors", &["account_id", "kind"]),
        ("contacts", &["account_id", "address"]),
        ("compose_draft_metadata", &["account_id", "draft_id"]),
    ];
    for (table, former_key) in tables {
        assert_rowid_table_key(&connection, table, former_key);
    }

    let columns = table_columns(&connection, "message_embeddings");
    assert_eq!(columns[0].0, "seq");
    assert_eq!(columns[0].2, 1);
    assert!(columns
        .iter()
        .find(|(name, _, _)| name == "account_id")
        .is_some_and(|(_, not_null, pk)| *not_null && *pk == 0));
    assert!(
        unique_indexed_column_sets(&connection, "message_embeddings")
            .iter()
            .any(|columns| columns == &["message_seq".to_owned(), "chunk_index".to_owned()])
    );
    let foreign_keys = connection
        .prepare("PRAGMA foreign_key_list(message_embeddings)")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(2))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(foreign_keys, vec!["messages"]);
}

#[test]
fn embedding_migrations_preserve_populated_v8_data_and_foreign_keys() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    for migration in [
        include_str!("../../migrations/V1__initial_schema.sql"),
        include_str!("../../migrations/V2__derive_label_unread_counts.sql"),
        include_str!("../../migrations/V3__failed_durable_operations_index.sql"),
        include_str!("../../migrations/V4__message_attachments.sql"),
        include_str!("../../migrations/V5__reconcile_staging.sql"),
        include_str!("../../migrations/V6__drop_reconcile_remote_labels_index.sql"),
        include_str!("../../migrations/V7__per_label_thread_latest_at.sql"),
        include_str!("../../migrations/V8__account_ai_config.sql"),
    ] {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .execute(
            "INSERT INTO accounts(id,email,display_name,created_at,updated_at) VALUES ('account','mail@example.com','Mail',1,1)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO messages(account_id,id,thread_id,sender,recipients,subject,sent_at,history_id) VALUES ('account','message','thread','sender','recipient','Subject',1,1)",
            [],
        )
        .unwrap();
    connection
        .execute_batch(include_str!("../../migrations/V9__message_embeddings.sql"))
        .unwrap();
    connection
        .execute_batch(include_str!(
            "../../migrations/V10__repair_embedding_invalidation_triggers.sql"
        ))
        .unwrap();
    connection
        .execute(
            "INSERT INTO message_embeddings(account_id,message_seq,chunk_index) VALUES ('account',1,0)",
            [],
        )
        .unwrap();
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
        0
    );
}

#[test]
fn thread_labels_stays_without_rowid_with_no_integer_key() {
    let connection = Storage::in_memory().unwrap();
    let columns = table_columns(&connection, "thread_labels");
    assert!(
        columns.iter().all(|(name, _, _)| name != "seq"),
        "thread_labels must not gain an integer key"
    );
    let schema: String = connection
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='thread_labels'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(schema.contains("WITHOUT ROWID"));

    let mut statement = connection
        .prepare("PRAGMA index_list(thread_labels)")
        .unwrap();
    let indexes: Vec<String> = statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(indexes.iter().any(|name| name == "thread_labels_by_thread"));
}

#[test]
fn message_labels_by_label_index_survives_the_squash() {
    let connection = Storage::in_memory().unwrap();
    let mut statement = connection
        .prepare("PRAGMA index_list(message_labels)")
        .unwrap();
    let indexes: Vec<String> = statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(indexes.iter().any(|name| name == "message_labels_by_label"));
}

#[test]
fn a_fresh_database_migrates_cleanly_with_no_foreign_key_violations() {
    let connection = Storage::in_memory().unwrap();
    let mut statement = connection.prepare("PRAGMA foreign_key_check").unwrap();
    let violations = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(
        violations.is_empty(),
        "unexpected FK violations: {violations:?}"
    );
}

#[test]
fn set_truncated_body_overwrites_and_clears_the_stored_snippet() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    MessageRepository::write_full_state(&connection, &message()).unwrap();

    MessageRepository::set_truncated_body(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        Some("truncated"),
    )
    .unwrap();
    assert_eq!(
        MessageRepository::get(&connection, "account", "message")
            .unwrap()
            .unwrap()
            .truncated_body,
        Some("truncated".to_owned())
    );

    MessageRepository::set_truncated_body(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        None,
    )
    .unwrap();
    assert_eq!(
        MessageRepository::get(&connection, "account", "message")
            .unwrap()
            .unwrap()
            .truncated_body,
        None
    );
}

#[test]
fn label_colour_pair_round_trips_and_is_absent_by_default() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    let mut label = Label {
        account_id: "account".into(),
        id: "Label_1".into(),
        name: "Clients".into(),
        kind: "user".into(),
        color: None,
        message_count: 0,
    };
    LabelRepository::upsert(&connection, &label).unwrap();
    assert_eq!(
        LabelRepository::get(&connection, "account", "Label_1")
            .unwrap()
            .unwrap()
            .color,
        None
    );

    label.color = Some(LabelColor {
        text: "#ffffff".into(),
        background: "#4a86e8".into(),
    });
    LabelRepository::upsert(&connection, &label).unwrap();
    assert_eq!(
        LabelRepository::get(&connection, "account", "Label_1")
            .unwrap()
            .unwrap()
            .color,
        label.color
    );
}

#[test]
fn validate_name_rejects_every_rule_distinguishably() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    assert_eq!(
        LabelRepository::validate_name(
            &connection,
            LabelNameCheck {
                account_id: "account",
                name: "",
                exclude_id: None
            }
        ),
        Err(LabelNameError::Empty)
    );
    assert_eq!(
        LabelRepository::validate_name(
            &connection,
            LabelNameCheck {
                account_id: "account",
                name: "a\\b",
                exclude_id: None
            }
        ),
        Err(LabelNameError::ForbiddenCharacters)
    );
}

#[tokio::test]
async fn storage_offloads_database_work() {
    let path = tempfile::NamedTempFile::new().unwrap();
    let storage = Storage::open(path.path()).unwrap();
    storage
        .run(|connection| {
            connection.execute(
                "INSERT INTO settings (key,value) VALUES ('theme','light')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        storage
            .run(|connection| connection.query_row(
                "SELECT value FROM settings WHERE key='theme'",
                [],
                |row| row.get::<_, String>(0)
            ))
            .await
            .unwrap(),
        "light"
    );
}

fn sample_attachments() -> Vec<Attachment> {
    vec![
        Attachment {
            attachment_id: "att-2".into(),
            filename: "second.pdf".into(),
            mime_type: "application/pdf".into(),
            size: 200,
            position: 1,
        },
        Attachment {
            attachment_id: "att-1".into(),
            filename: "first.pdf".into(),
            mime_type: "application/pdf".into(),
            size: 100,
            position: 0,
        },
    ]
}

fn assert_no_foreign_key_violations(connection: &rusqlite::Connection) {
    let mut statement = connection.prepare("PRAGMA foreign_key_check").unwrap();
    let violations = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(
        violations.is_empty(),
        "unexpected FK violations: {violations:?}"
    );
}

#[test]
fn message_attachments_round_trip_in_sender_order_and_cascade_delete_on_an_index() {
    let connection = Storage::in_memory().unwrap();
    AccountRepository::upsert(&connection, &account()).unwrap();
    MessageRepository::write_full_state(&connection, &message()).unwrap();

    AttachmentRepository::replace_for_message(
        &connection,
        MessageKey {
            account_id: "account",
            message_id: "message",
        },
        &sample_attachments(),
    )
    .unwrap();

    let stored = AttachmentRepository::for_message(&connection, "account", "message").unwrap();
    let ids: Vec<_> = stored
        .iter()
        .map(|value| value.attachment_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["att-1", "att-2"],
        "attachments must read back ordered by sender position, not insertion order"
    );
    assert_eq!(
        AttachmentRepository::get(
            &connection,
            MessageKey {
                account_id: "account",
                message_id: "message"
            },
            "att-1"
        )
        .unwrap()
        .unwrap()
        .filename,
        "first.pdf"
    );

    assert_no_foreign_key_violations(&connection);

    let cascade_plan = query_plan(
        &connection,
        "EXPLAIN QUERY PLAN DELETE FROM message_attachments WHERE account_id='account' AND message_id='message'",
    );
    assert!(plan_has(&cascade_plan, "message_attachments") || plan_has(&cascade_plan, "SEARCH"));
    assert!(!plan_has(&cascade_plan, "SCAN message_attachments"));

    MessageRepository::delete(&connection, "account", "message").unwrap();
    assert!(
        AttachmentRepository::for_message(&connection, "account", "message")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn conversation_payload_joins_are_index_driven_and_carry_no_visibility_subquery() {
    let connection = Storage::in_memory().unwrap();
    let attachment_plan = query_plan(
        &connection,
        "EXPLAIN QUERY PLAN SELECT a.message_id,a.attachment_id
         FROM messages m CROSS JOIN message_attachments a
         WHERE m.account_id='account' AND m.thread_id='thread'
           AND a.account_id=m.account_id AND a.message_id=m.id",
    );
    assert!(attachment_plan.iter().any(|step| step.contains("SEARCH a")));
    assert!(!attachment_plan
        .iter()
        .any(|step| step.contains("TEMP B-TREE") || step.contains("SCAN a")));
    assert!(!attachment_plan.iter().any(|step| step.contains("SUBQUERY")));

    let inline_plan = query_plan(
        &connection,
        "EXPLAIN QUERY PLAN SELECT content_id FROM message_inline_parts WHERE account_id='account' AND message_id='message'",
    );
    assert!(inline_plan
        .iter()
        .any(|step| step.contains("message_inline_parts")));
    assert!(!inline_plan.iter().any(|step| step.contains("TEMP B-TREE")));
    assert!(!inline_plan.iter().any(|step| step.contains("SUBQUERY")));

    let label_plan = query_plan(
        &connection,
        "EXPLAIN QUERY PLAN SELECT ml.message_id,ml.label_id
         FROM messages m CROSS JOIN message_labels ml
         WHERE m.account_id='account' AND m.thread_id='thread'
           AND ml.account_id=m.account_id AND ml.message_id=m.id",
    );
    assert!(label_plan.iter().any(|step| step.contains("SEARCH ml")));
    assert!(!label_plan
        .iter()
        .any(|step| step.contains("TEMP B-TREE") || step.contains("SCAN ml")));
    assert!(!label_plan.iter().any(|step| step.contains("SUBQUERY")));
}

#[test]
fn conversation_scope_uses_message_label_membership_without_a_temp_b_tree() {
    let connection = Storage::in_memory().unwrap();
    let plan = query_plan(&connection, "EXPLAIN QUERY PLAN SELECT m.id FROM messages m WHERE m.account_id='account' AND m.thread_id='thread' AND NOT EXISTS (SELECT 1 FROM message_labels ml WHERE ml.account_id=m.account_id AND ml.message_id=m.id AND ml.label_id IN ('TRASH','SPAM')) ORDER BY m.sent_at,m.id");
    assert!(plan.iter().any(|step| step.contains("SEARCH ml")));
    assert!(!plan.iter().any(|step| step.contains("TEMP B-TREE")));
    assert!(!plan.iter().any(|step| step.contains("SCAN ml")));
}
