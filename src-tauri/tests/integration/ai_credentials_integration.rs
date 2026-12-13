use latentmail_lib::ai::AiEndpoint;
use latentmail_lib::{
    ai::{credentials, provider::ProviderError, AiConfigDto},
    storage::{Storage, ThinkingLevel},
};

#[test]
fn account_keys_are_isolated_and_write_only_storage_replaces_and_clears() {
    credentials::clear(AiEndpoint::Shared, "account-a").unwrap();
    credentials::clear(AiEndpoint::Shared, "account-b").unwrap();
    credentials::save(AiEndpoint::Shared, "account-a", "first").unwrap();
    credentials::save(AiEndpoint::Shared, "account-b", "second").unwrap();
    credentials::save(AiEndpoint::Shared, "account-a", "replacement").unwrap();
    assert_eq!(
        credentials::load(AiEndpoint::Shared, "account-a").unwrap(),
        Some("replacement".into())
    );
    assert_eq!(
        credentials::load(AiEndpoint::Shared, "account-b").unwrap(),
        Some("second".into())
    );
    credentials::clear(AiEndpoint::Shared, "account-a").unwrap();
    assert_eq!(
        credentials::load(AiEndpoint::Shared, "account-a").unwrap(),
        None
    );
}

fn assert_errors_omit_secret(secret: &str) {
    for error in [
        ProviderError::Transport,
        ProviderError::RateLimited,
        ProviderError::Server,
        ProviderError::Authentication,
        ProviderError::Response,
        ProviderError::ReasoningBudget,
        ProviderError::ToolsUnsupported,
        ProviderError::ContextExceeded,
    ] {
        assert!(!error.to_string().contains(secret));
    }
}

#[test]
fn keys_are_absent_from_database_payloads_and_provider_errors() {
    let key = "real-ai-api-key";
    credentials::clear(AiEndpoint::Shared, "credential-account").unwrap();
    credentials::clear(AiEndpoint::Shared, "other-account").unwrap();
    credentials::save(AiEndpoint::Shared, "credential-account", key).unwrap();
    credentials::save(AiEndpoint::Shared, "other-account", "other-ai-api-key").unwrap();
    assert_eq!(
        credentials::load(AiEndpoint::Shared, "credential-account")
            .unwrap()
            .as_deref(),
        Some(key)
    );
    assert_eq!(
        credentials::load(AiEndpoint::Shared, "other-account")
            .unwrap()
            .as_deref(),
        Some("other-ai-api-key")
    );
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("mail.db");
    let storage = Storage::open(&database).unwrap();
    let connection = storage.connection().unwrap();
    let schema: String = connection
        .query_row(
            "SELECT group_concat(sql, ' ') FROM sqlite_master WHERE type='table'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!schema.contains("api_key"));
    let payload = serde_json::to_string(&AiConfigDto {
        account_id: "account".into(),
        email: "mail@example.com".into(),
        display_name: "Mail".into(),
        enabled: true,
        base_url: Some("http://127.0.0.1/v1/".into()),
        embedding_base_url: None,
        chat_model: None,
        embedding_model: None,
        embedding_dimensions: None,
        has_api_key: true,
        has_embedding_api_key: false,
        index_paused: false,
        thinking_level: ThinkingLevel::None,
        thinking_budget_tokens: None,
        context_window_tokens: 32_768,
    })
    .unwrap();
    assert!(!payload.contains(key));
    assert_errors_omit_secret(key);
    drop(connection);
    drop(storage);
    assert!(!std::fs::read(database)
        .unwrap()
        .windows(key.len())
        .any(|bytes| bytes == key.as_bytes()));
    credentials::clear(AiEndpoint::Shared, "credential-account").unwrap();
    credentials::clear(AiEndpoint::Shared, "other-account").unwrap();
}
