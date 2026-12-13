use latentmail_lib::ai::{AiEndpoint, EndpointTarget};
use std::sync::{Arc, Mutex};

use latentmail_lib::{
    ai::{
        commands::{
            self, SetAiContextWindowPayload, SetAiEnabledPayload, SetAiThinkingBudgetPayload,
            SetAiThinkingPayload, StartAiChatPayload,
        },
        harness::{
            session::{SessionBeginRequest, SessionRegistry},
            validate_question, QUESTION_LIMIT,
        },
        AiService, BaseUrlUpdate, ChatModelUpdate, EnabledUpdate, ThinkingBudgetUpdate,
        ThinkingUpdate, TokenCountUpdate,
    },
    events::AI_CONFIG,
    ipc::{AppServices, CommandPayload},
    storage::{
        Account, AccountAiConfigRepository, AccountRepository, EmbeddingModelSpec, Storage,
        ThinkingLevel, DEFAULT_CONTEXT_WINDOW_TOKENS, HIGH_THINKING_BUDGET_TOKENS,
        LOW_THINKING_BUDGET_TOKENS, MAX_CONTEXT_WINDOW_TOKENS, MAX_THINKING_BUDGET_TOKENS,
        MEDIUM_THINKING_BUDGET_TOKENS, MIN_CONTEXT_WINDOW_TOKENS, MIN_THINKING_BUDGET_TOKENS,
        XHIGH_THINKING_BUDGET_TOKENS,
    },
};
use tauri::{Listener, Manager};

mod pre_v12_migrations {
    use refinery::embed_migrations;

    embed_migrations!("./migrations");
}

fn make_account(account_id: &str, email: &str) -> Account {
    Account {
        id: account_id.into(),
        email: email.into(),
        display_name: account_id.into(),
        avatar_url: None,
        history_id: None,
        needs_reauthentication: false,
        created_at: 1,
        updated_at: 1,
    }
}

struct SettingsHarness {
    _directory: tempfile::TempDir,
    storage: Storage,
    app: tauri::App<tauri::test::MockRuntime>,
    service: AiService,
}

fn build_harness() -> SettingsHarness {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    AccountRepository::upsert(
        &storage.connection().unwrap(),
        &make_account("account", "account@example.com"),
    )
    .unwrap();
    let service = AiService::new(storage.clone());
    let app = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    app.manage(service.clone());
    SettingsHarness {
        _directory: directory,
        storage: storage,
        app: app,
        service: service,
    }
}

#[test]
fn v12_migration_preserves_populated_configs_and_applies_defaults_with_valid_foreign_keys() {
    let mut connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.pragma_update(None, "foreign_keys", "ON").unwrap();
    pre_v12_migrations::migrations::runner()
        .set_target(refinery::Target::Version(11))
        .run(&mut connection)
        .unwrap();

    AccountRepository::upsert(&connection, &make_account("account-a", "a@example.com")).unwrap();
    AccountRepository::upsert(&connection, &make_account("account-b", "b@example.com")).unwrap();
    connection
        .execute(
            "INSERT INTO account_ai_config (account_id,enabled,index_paused,base_url,chat_model,embedding_model,embedding_dimensions) VALUES (?1,1,1,?2,?3,?4,768)",
            rusqlite::params!["account-a", "http://127.0.0.1:8080/v1/", "qwen3", "nomic-embed"],
        )
        .unwrap();

    pre_v12_migrations::migrations::runner()
        .run(&mut connection)
        .unwrap();

    let fk_violations: i64 = connection
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(fk_violations, 0);

    let config_a = AccountAiConfigRepository::get(&connection, "account-a")
        .unwrap()
        .unwrap();
    assert!(config_a.enabled);
    assert!(config_a.index_paused);
    assert_eq!(
        config_a.base_url.as_deref(),
        Some("http://127.0.0.1:8080/v1/")
    );
    assert_eq!(config_a.chat_model.as_deref(), Some("qwen3"));
    assert_eq!(config_a.embedding_model.as_deref(), Some("nomic-embed"));
    assert_eq!(config_a.embedding_dimensions, Some(768));
    assert_eq!(config_a.thinking_level, ThinkingLevel::None);
    assert_eq!(config_a.context_window_tokens, DEFAULT_CONTEXT_WINDOW_TOKENS);

    assert!(AccountAiConfigRepository::get(&connection, "account-b")
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn assistant_settings_default_when_unconfigured_and_round_trip_through_commands_and_events() {
    let harness = build_harness();
    let app = &harness.app;
    let announced: Arc<Mutex<Vec<String>>> = Arc::default();
    let listener_announced = Arc::clone(&announced);
    app.listen(AI_CONFIG, move |event| {
        listener_announced
            .lock()
            .unwrap()
            .push(event.payload().to_owned());
    });

    let initial = commands::read_ai_configs(AppServices::new(app.handle()))
        .await
        .unwrap();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].thinking_level, ThinkingLevel::None);
    assert_eq!(initial[0].thinking_budget_tokens, None);
    assert_eq!(
        initial[0].context_window_tokens,
        DEFAULT_CONTEXT_WINDOW_TOKENS
    );
    let initial_json = serde_json::to_value(&initial[0]).unwrap();
    assert_eq!(initial_json["thinkingLevel"], "none");
    assert!(initial_json["thinkingBudgetTokens"].is_null());
    assert_eq!(
        initial_json["contextWindowTokens"],
        DEFAULT_CONTEXT_WINDOW_TOKENS
    );

    save_every_assistant_setting(app).await;

    let updated = commands::read_ai_configs(AppServices::new(app.handle()))
        .await
        .unwrap();
    assert_eq!(updated[0].thinking_level, ThinkingLevel::High);
    assert_eq!(updated[0].thinking_budget_tokens, Some(12_000));
    assert_eq!(updated[0].context_window_tokens, 65_536);

    let stored = harness.service.config_for("account").await.unwrap();
    assert_eq!(stored.thinking_level, ThinkingLevel::High);
    assert_eq!(stored.thinking_budget_tokens, Some(12_000));
    assert_eq!(stored.context_window_tokens, 65_536);

    let events = announced.lock().unwrap().clone();
    assert_eq!(events.len(), 3);
    for payload in events {
        let parsed: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(parsed["accountId"], "account");
    }
}

async fn save_every_assistant_setting(app: &tauri::App<tauri::test::MockRuntime>) {
    commands::set_ai_thinking(
        AppServices::new(app.handle()),
        CommandPayload(SetAiThinkingPayload {
            account_id: "account".into(),
            level: ThinkingLevel::High,
        }),
    )
    .await
    .unwrap();
    commands::set_ai_thinking_budget(
        AppServices::new(app.handle()),
        CommandPayload(SetAiThinkingBudgetPayload {
            account_id: "account".into(),
            tokens: Some(12_000),
        }),
    )
    .await
    .unwrap();
    commands::set_ai_context_window(
        AppServices::new(app.handle()),
        CommandPayload(SetAiContextWindowPayload {
            account_id: "account".into(),
            tokens: 65_536,
        }),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn context_window_validation_accepts_bounds_and_rejects_out_of_range_values() {
    let harness = build_harness();
    let app = &harness.app;

    for invalid_tokens in [
        -1,
        0,
        MIN_CONTEXT_WINDOW_TOKENS - 1,
        MAX_CONTEXT_WINDOW_TOKENS + 1,
    ] {
        let error = commands::set_ai_context_window(
            AppServices::new(app.handle()),
            CommandPayload(SetAiContextWindowPayload {
                account_id: "account".into(),
                tokens: invalid_tokens,
            }),
        )
        .await
        .unwrap_err();
        assert!(error.contains(&MIN_CONTEXT_WINDOW_TOKENS.to_string()));
        assert!(error.contains(&MAX_CONTEXT_WINDOW_TOKENS.to_string()));
    }
    assert_valid_context_window_bounds(&harness).await;
}

async fn assert_valid_context_window_bounds(harness: &SettingsHarness) {
    let app = &harness.app;
    for valid_tokens in [MIN_CONTEXT_WINDOW_TOKENS, MAX_CONTEXT_WINDOW_TOKENS] {
        commands::set_ai_context_window(
            AppServices::new(app.handle()),
            CommandPayload(SetAiContextWindowPayload {
                account_id: "account".into(),
                tokens: valid_tokens,
            }),
        )
        .await
        .unwrap();
        let stored = harness.service.config_for("account").await.unwrap();
        assert_eq!(stored.context_window_tokens, valid_tokens);
    }
    harness
        .service
        .set_thinking(
            app.handle(),
            ThinkingUpdate {
                account_id: "account".into(),
                level: ThinkingLevel::Low,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        harness
            .service
            .config_for("account")
            .await
            .unwrap()
            .thinking_level,
        ThinkingLevel::Low
    );
    assert!(harness
        .service
        .set_context_window(
            app.handle(),
            TokenCountUpdate {
                account_id: "account".into(),
                tokens: 1_000,
            },
        )
        .await
        .is_err());
}

#[tokio::test]
async fn thinking_budget_validation_accepts_bounds_and_rejects_out_of_range_values() {
    let harness = build_harness();
    let app = &harness.app;

    for invalid_tokens in [
        -1,
        0,
        MIN_THINKING_BUDGET_TOKENS - 1,
        MAX_THINKING_BUDGET_TOKENS + 1,
    ] {
        let error = commands::set_ai_thinking_budget(
            AppServices::new(app.handle()),
            CommandPayload(SetAiThinkingBudgetPayload {
                account_id: "account".into(),
                tokens: Some(invalid_tokens),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error,
            format!(
                "Thinking budget must be between {MIN_THINKING_BUDGET_TOKENS} and {MAX_THINKING_BUDGET_TOKENS} tokens"
            )
        );
    }
    for valid_tokens in [MIN_THINKING_BUDGET_TOKENS, MAX_THINKING_BUDGET_TOKENS] {
        harness
            .service
            .set_thinking_budget(
                app.handle(),
                ThinkingBudgetUpdate {
                    account_id: "account".into(),
                    tokens: Some(valid_tokens),
                },
            )
            .await
            .unwrap();
        let stored = harness.service.config_for("account").await.unwrap();
        assert_eq!(stored.thinking_budget_tokens, Some(valid_tokens));
    }
    commands::set_ai_thinking_budget(
        AppServices::new(app.handle()),
        CommandPayload(SetAiThinkingBudgetPayload {
            account_id: "account".into(),
            tokens: None,
        }),
    )
    .await
    .unwrap();
    let cleared = harness.service.config_for("account").await.unwrap();
    assert_eq!(cleared.thinking_budget_tokens, None);
}

#[test]
fn each_thinking_level_brings_its_own_budget_unless_an_override_replaces_it() {
    let expected_defaults = [
        (ThinkingLevel::None, 0),
        (ThinkingLevel::Low, LOW_THINKING_BUDGET_TOKENS),
        (ThinkingLevel::Medium, MEDIUM_THINKING_BUDGET_TOKENS),
        (ThinkingLevel::High, HIGH_THINKING_BUDGET_TOKENS),
        (ThinkingLevel::Xhigh, XHIGH_THINKING_BUDGET_TOKENS),
    ];
    for (level, expected_budget) in expected_defaults {
        assert_eq!(level.default_budget_tokens(), expected_budget);
        assert_eq!(level.budget_tokens(None), expected_budget);
    }
    assert_eq!(ThinkingLevel::Low.budget_tokens(Some(5_000)), 5_000);
    assert_eq!(ThinkingLevel::Xhigh.budget_tokens(Some(5_000)), 5_000);
    assert_eq!(ThinkingLevel::None.budget_tokens(Some(5_000)), 0);
}

#[test]
fn only_extra_high_falls_back_to_a_more_widely_supported_level() {
    assert_eq!(ThinkingLevel::Xhigh.widely_supported(), ThinkingLevel::High);
    for level in [
        ThinkingLevel::None,
        ThinkingLevel::Low,
        ThinkingLevel::Medium,
        ThinkingLevel::High,
    ] {
        assert_eq!(level.widely_supported(), level);
    }
}

#[test]
fn every_thinking_level_round_trips_through_its_stored_column_and_ipc_name() {
    let harness = build_harness();
    let connection = harness.storage.connection().unwrap();
    for level in ThinkingLevel::ALL {
        AccountAiConfigRepository::set_thinking_level(&connection, "account", level).unwrap();
        let stored = AccountAiConfigRepository::get(&connection, "account")
            .unwrap()
            .unwrap();
        assert_eq!(stored.thinking_level, level);
        assert_eq!(serde_json::to_value(level).unwrap(), level.as_str());
        assert_eq!(ThinkingLevel::from_stored(level.as_str()), Some(level));
    }
    assert_eq!(ThinkingLevel::from_stored("extreme"), None);
    let rejected = connection.execute(
        "UPDATE account_ai_config SET thinking_level='extreme' WHERE account_id='account'",
        [],
    );
    assert!(rejected.is_err());
}

#[test]
fn v14_migration_maps_thinking_switch_to_levels_and_defaults_the_budget_with_valid_foreign_keys() {
    let mut connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.pragma_update(None, "foreign_keys", "ON").unwrap();
    pre_v12_migrations::migrations::runner()
        .set_target(refinery::Target::Version(13))
        .run(&mut connection)
        .unwrap();

    AccountRepository::upsert(&connection, &make_account("thinking-on", "on@example.com")).unwrap();
    AccountRepository::upsert(&connection, &make_account("thinking-off", "off@example.com"))
        .unwrap();
    connection
        .execute(
            "INSERT INTO account_ai_config (account_id,enabled,chat_model,thinking_enabled,context_window_tokens) VALUES ('thinking-on',1,'qwen3',1,65536),('thinking-off',1,'qwen3',0,32768)",
            [],
        )
        .unwrap();

    pre_v12_migrations::migrations::runner()
        .run(&mut connection)
        .unwrap();

    let fk_violations: i64 = connection
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(fk_violations, 0);

    let thinking_on = AccountAiConfigRepository::get(&connection, "thinking-on")
        .unwrap()
        .unwrap();
    assert_eq!(thinking_on.thinking_level, ThinkingLevel::Medium);
    assert_eq!(thinking_on.thinking_budget_tokens, None);
    assert_eq!(thinking_on.context_window_tokens, 65_536);
    assert_eq!(thinking_on.chat_model.as_deref(), Some("qwen3"));

    let thinking_off = AccountAiConfigRepository::get(&connection, "thinking-off")
        .unwrap()
        .unwrap();
    assert_eq!(thinking_off.thinking_level, ThinkingLevel::None);
    assert_eq!(thinking_off.thinking_budget_tokens, None);

    let has_removed_column: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('account_ai_config') WHERE name='thinking_enabled')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!has_removed_column);
}

#[test]
fn v15_migration_clears_the_old_default_budget_keeps_typed_budgets_and_accepts_extra_high() {
    let mut connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.pragma_update(None, "foreign_keys", "ON").unwrap();
    pre_v12_migrations::migrations::runner()
        .set_target(refinery::Target::Version(14))
        .run(&mut connection)
        .unwrap();

    AccountRepository::upsert(&connection, &make_account("old-default", "old@example.com"))
        .unwrap();
    AccountRepository::upsert(&connection, &make_account("typed", "typed@example.com")).unwrap();
    connection
        .execute(
            "INSERT INTO account_ai_config (account_id,enabled,base_url,embedding_base_url,chat_model,embedding_model,embedding_dimensions,index_paused,context_window_tokens,thinking_level,thinking_budget_tokens) VALUES ('old-default',1,'http://a/v1/','http://e/v1/','qwen3','bge',1024,1,65536,'high',4096),('typed',0,NULL,NULL,NULL,NULL,NULL,0,32768,'low',12000)",
            [],
        )
        .unwrap();

    pre_v12_migrations::migrations::runner()
        .run(&mut connection)
        .unwrap();

    let fk_violations: i64 = connection
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(fk_violations, 0);

    let old_default = AccountAiConfigRepository::get(&connection, "old-default")
        .unwrap()
        .unwrap();
    assert_eq!(old_default.thinking_budget_tokens, None);
    assert_eq!(old_default.thinking_level, ThinkingLevel::High);
    assert!(old_default.enabled);
    assert!(old_default.index_paused);
    assert_eq!(old_default.base_url.as_deref(), Some("http://a/v1/"));
    assert_eq!(old_default.embedding_base_url.as_deref(), Some("http://e/v1/"));
    assert_eq!(old_default.chat_model.as_deref(), Some("qwen3"));
    assert_eq!(old_default.embedding_model.as_deref(), Some("bge"));
    assert_eq!(old_default.embedding_dimensions, Some(1024));
    assert_eq!(old_default.context_window_tokens, 65_536);

    let typed = AccountAiConfigRepository::get(&connection, "typed")
        .unwrap()
        .unwrap();
    assert_eq!(typed.thinking_budget_tokens, Some(12_000));
    assert_eq!(typed.thinking_level, ThinkingLevel::Low);

    AccountAiConfigRepository::set_thinking_level(&connection, "typed", ThinkingLevel::Xhigh)
        .unwrap();
    let extra_high = AccountAiConfigRepository::get(&connection, "typed")
        .unwrap()
        .unwrap();
    assert_eq!(extra_high.thinking_level, ThinkingLevel::Xhigh);

    connection
        .execute("DELETE FROM accounts WHERE id='typed'", [])
        .unwrap();
    assert!(AccountAiConfigRepository::get(&connection, "typed")
        .unwrap()
        .is_none());
}

async fn configure_minimal_chat_settings(harness: &SettingsHarness) {
    let app = &harness.app;
    harness
        .service
        .set_enabled(
            app.handle(),
            EnabledUpdate {
                account_id: "account".into(),
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        harness.service.chat_ready("account").await.unwrap_err(),
        "Save an API root first"
    );
    harness
        .service
        .set_base_url(
            app.handle(),
            BaseUrlUpdate {
                target: EndpointTarget {
                    account_id: "account".into(),
                    endpoint: AiEndpoint::Shared,
                },
                base_url: "http://127.0.0.1:8080/v1".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        harness.service.chat_ready("account").await.unwrap_err(),
        "Select a chat model first"
    );
    harness
        .service
        .set_chat_model(
            app.handle(),
            ChatModelUpdate {
                account_id: "account".into(),
                model: Some("qwen3".into()),
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn chat_ready_requires_only_enabled_api_root_and_chat_model_without_semantic_index() {
    let harness = build_harness();
    commands::set_ai_enabled(
        AppServices::new(harness.app.handle()),
        CommandPayload(SetAiEnabledPayload {
            account_id: "account".into(),
            enabled: false,
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        harness.service.chat_ready("account").await.unwrap_err(),
        "AI is turned off for this account"
    );

    configure_minimal_chat_settings(&harness).await;
    assert!(harness.service.chat_ready("account").await.is_ok());

    AccountAiConfigRepository::set_embedding_model(
        &harness.storage.connection().unwrap(),
        "account",
        EmbeddingModelSpec {
            model: "embed",
            dimensions: 2,
        },
    )
    .unwrap();
    assert!(harness.service.chat_ready("account").await.is_ok());
}

#[tokio::test]
async fn start_ai_chat_rejects_unready_account_and_cancel_uses_session_registry() {
    let harness = build_harness();
    let app = &harness.app;

    let error = commands::start_ai_chat(
        AppServices::new(app.handle()),
        CommandPayload(StartAiChatPayload {
            account_id: "account".into(),
            session_id: "session-1".into(),
            question: "What was my last bill?".into(),
            open_thread_id: Some("thread-42".into()),
            thinking_override: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error, "AI is turned off for this account");

    let run = harness
        .service
        .session()
        .begin(SessionBeginRequest {
            account_id: "account",
            session_id: "session-1",
            question: "hello",
            open_thread_id: Some("thread-1"),
        })
        .unwrap();
    assert_eq!(run.open_thread_id.as_deref(), Some("thread-1"));
    assert!(
        !commands::cancel_ai_chat(AppServices::new(app.handle()), "wrong-id".into())
            .await
            .unwrap()
    );
    assert!(
        commands::cancel_ai_chat(AppServices::new(app.handle()), run.request_id.clone())
            .await
            .unwrap()
    );
    assert!(run.cancel.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn question_validation_and_session_registry_enforce_single_active_request_and_identity() {
    assert_eq!(validate_question("  hello  ").unwrap(), "hello");
    assert_eq!(validate_question("   ").unwrap_err(), "Ask a question first");
    let max_question = "a".repeat(QUESTION_LIMIT);
    assert_eq!(validate_question(&max_question).unwrap().len(), QUESTION_LIMIT);
    let oversized = "a".repeat(QUESTION_LIMIT + 1);
    assert!(validate_question(&oversized).is_err());

    let registry = SessionRegistry::default();
    let first = registry
        .begin(SessionBeginRequest {
            account_id: "account-1",
            session_id: "session-1",
            question: "first",
            open_thread_id: None,
        })
        .unwrap();
    let duplicate = registry.begin(SessionBeginRequest {
        account_id: "account-1",
        session_id: "session-1",
        question: "second",
        open_thread_id: None,
    });
    assert!(duplicate.is_err());
    assert!(!registry.retire("other-id").unwrap());
    assert!(registry.retire(&first.request_id).unwrap());
    assert!(!registry.retire(&first.request_id).unwrap());

    let second = registry
        .begin(SessionBeginRequest {
            account_id: "account-2",
            session_id: "session-2",
            question: "third",
            open_thread_id: Some("thread-9"),
        })
        .unwrap();
    registry.clear_account("account-1").unwrap();
    assert!(!second.cancel.load(std::sync::atomic::Ordering::SeqCst));
    registry.clear_account("account-2").unwrap();
    assert!(second.cancel.load(std::sync::atomic::Ordering::SeqCst));
}
