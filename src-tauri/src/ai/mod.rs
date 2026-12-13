pub mod chunker;
pub mod commands;
pub mod credentials;
pub mod endpoint;
pub mod harness;
pub mod index;
pub mod provider;
pub mod tools;

pub use endpoint::AiEndpoint;

use crate::storage::{
    AccountAiConfigRepository, AccountRepository, Storage, ThinkingLevel,
    DEFAULT_CONTEXT_WINDOW_TOKENS, MAX_CONTEXT_WINDOW_TOKENS, MAX_THINKING_BUDGET_TOKENS,
    MIN_CONTEXT_WINDOW_TOKENS, MIN_THINKING_BUDGET_TOKENS,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Emitter, Manager, Runtime};

#[derive(Clone)]
struct AccountSet {
    entries: Arc<Mutex<HashSet<String>>>,
    label: &'static str,
}

impl AccountSet {
    fn new(label: &'static str) -> Self {
        Self {
            entries: Arc::default(),
            label: label,
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashSet<String>>, String> {
        self.entries
            .lock()
            .map_err(|_| format!("{} lock poisoned", self.label))
    }

    fn insert(&self, account_id: &str) -> Result<(), String> {
        self.lock()?.insert(account_id.to_owned());
        Ok(())
    }

    fn remove(&self, account_id: &str) -> Result<(), String> {
        self.lock()?.remove(account_id);
        Ok(())
    }

    fn contains(&self, account_id: &str) -> Result<bool, String> {
        Ok(self.lock()?.contains(account_id))
    }
}

#[derive(Clone)]
struct AccountMap<Value> {
    entries: Arc<Mutex<HashMap<String, Value>>>,
    label: &'static str,
}

impl<Value: Clone> AccountMap<Value> {
    fn new(label: &'static str) -> Self {
        Self {
            entries: Arc::default(),
            label: label,
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, Value>>, String> {
        self.entries
            .lock()
            .map_err(|_| format!("{} lock poisoned", self.label))
    }

    fn get(&self, account_id: &str) -> Result<Option<Value>, String> {
        Ok(self.lock()?.get(account_id).cloned())
    }

    fn insert(&self, account_id: &str, value: Value) -> Result<(), String> {
        self.lock()?.insert(account_id.to_owned(), value);
        Ok(())
    }

    fn remove(&self, account_id: &str) -> Result<(), String> {
        self.lock()?.remove(account_id);
        Ok(())
    }
}

pub struct EnabledUpdate {
    pub account_id: String,
    pub enabled: bool,
}

#[derive(Clone)]
pub struct EndpointTarget {
    pub account_id: String,
    pub endpoint: AiEndpoint,
}

pub struct BaseUrlUpdate {
    pub target: EndpointTarget,
    pub base_url: String,
}

pub struct ApiKeyUpdate {
    pub target: EndpointTarget,
    pub api_key: String,
}

pub struct ChatModelUpdate {
    pub account_id: String,
    pub model: Option<String>,
}

pub struct EmbeddingModelUpdate {
    pub account_id: String,
    pub model: String,
    pub dimensions: i64,
}

pub struct SelectEmbeddingRequest {
    pub account_id: String,
    pub model: String,
}

pub struct ThinkingUpdate {
    pub account_id: String,
    pub level: ThinkingLevel,
}

pub struct TokenCountUpdate {
    pub account_id: String,
    pub tokens: i64,
}

pub struct ThinkingBudgetUpdate {
    pub account_id: String,
    pub tokens: Option<i64>,
}

struct TokenCountRange {
    setting: &'static str,
    min: i64,
    max: i64,
}

impl TokenCountRange {
    fn check(&self, tokens: i64) -> Result<(), String> {
        if (self.min..=self.max).contains(&tokens) {
            return Ok(());
        }
        Err(format!(
            "{} must be between {} and {} tokens",
            self.setting, self.min, self.max
        ))
    }

    fn check_when_set(&self, tokens: Option<i64>) -> Result<(), String> {
        let Some(tokens) = tokens else {
            return Ok(());
        };
        self.check(tokens)
    }
}

const CONTEXT_WINDOW_RANGE: TokenCountRange = TokenCountRange {
    setting: "Context window",
    min: MIN_CONTEXT_WINDOW_TOKENS,
    max: MAX_CONTEXT_WINDOW_TOKENS,
};

const THINKING_BUDGET_RANGE: TokenCountRange = TokenCountRange {
    setting: "Thinking budget",
    min: MIN_THINKING_BUDGET_TOKENS,
    max: MAX_THINKING_BUDGET_TOKENS,
};

#[derive(Clone)]
pub struct AiService {
    storage: Storage,
    removing: AccountSet,
    reconfiguring: AccountSet,
    index_errors: AccountMap<String>,
    index_states: AccountMap<IndexState>,
    session: harness::session::SessionRegistry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IndexState {
    NotStarted,
    Preparing,
    Building,
    Complete,
    Partial,
    Paused,
    Interrupted,
    Unavailable,
    NeedsRebuild,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfigDto {
    pub account_id: String,
    pub email: String,
    pub display_name: String,
    pub enabled: bool,
    pub base_url: Option<String>,
    pub embedding_base_url: Option<String>,
    pub chat_model: Option<String>,
    pub embedding_model: Option<String>,
    pub embedding_dimensions: Option<i64>,
    pub has_api_key: bool,
    pub has_embedding_api_key: bool,
    pub index_paused: bool,
    pub thinking_level: ThinkingLevel,
    pub thinking_budget_tokens: Option<i64>,
    pub context_window_tokens: i64,
}

impl AiService {
    pub fn new(storage: Storage) -> Self {
        Self {
            storage: storage,
            removing: AccountSet::new("AI removal"),
            reconfiguring: AccountSet::new("AI reconfiguration"),
            index_errors: AccountMap::new("AI index error"),
            index_states: AccountMap::new("AI index state"),
            session: harness::session::SessionRegistry::default(),
        }
    }

    pub fn session(&self) -> &harness::session::SessionRegistry {
        &self.session
    }

    pub async fn chat_ready(&self, account_id: &str) -> Result<(), String> {
        self.require_account(account_id).await?;
        let id = account_id.to_owned();
        let config = self
            .storage
            .run(move |connection| AccountAiConfigRepository::get(connection, &id))
            .await
            .map_err(|error| error.to_string())?
            .filter(|value| value.enabled)
            .ok_or_else(|| "AI is turned off for this account".to_owned())?;
        if config.base_url.is_none() {
            return Err("Save an API root first".to_owned());
        }
        if config.chat_model.is_none() {
            return Err("Select a chat model first".to_owned());
        }
        Ok(())
    }

    pub async fn account_email(&self, account_id: &str) -> Result<String, String> {
        let id = account_id.to_owned();
        self.storage
            .run(move |connection| AccountRepository::get(connection, &id))
            .await
            .map_err(|error| error.to_string())?
            .map(|account| account.email)
            .ok_or_else(|| "Account does not exist".to_owned())
    }

    pub async fn configs(&self) -> Result<Vec<AiConfigDto>, String> {
        let rows = self
            .storage
            .run(|connection| {
                let configs = AccountAiConfigRepository::list(connection)?;
                let lookup: HashMap<_, _> = configs
                    .into_iter()
                    .map(|config| (config.account_id.clone(), config))
                    .collect();
                Ok(AccountRepository::list(connection)?
                    .into_iter()
                    .map(|account| build_config_dto(account, &lookup))
                    .collect::<Vec<_>>())
            })
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows)
    }

    pub async fn config_for(
        &self,
        account_id: &str,
    ) -> Result<crate::storage::AccountAiConfig, String> {
        let id = account_id.to_owned();
        self.storage
            .run(move |connection| {
                AccountAiConfigRepository::get(connection, &id)?
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)
            })
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn require_account(&self, account_id: &str) -> Result<(), String> {
        let account_id = account_id.to_owned();
        self.storage
            .run(move |connection| AccountRepository::get(connection, &account_id))
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Account does not exist".to_owned())
            .map(|_| ())
    }

    pub async fn chat_provider(&self, account_id: &str) -> Result<provider::Provider, String> {
        let config = self.config_for(account_id).await?;
        AiEndpoint::Shared.provider(&config)
    }

    pub async fn embedding_provider(&self, account_id: &str) -> Result<provider::Provider, String> {
        let config = self.config_for(account_id).await?;
        AiEndpoint::serving_embeddings(&config).provider(&config)
    }

    pub async fn test_connection(&self, target: &EndpointTarget) -> Result<usize, String> {
        Ok(self.list_models(target).await?.len())
    }

    pub async fn list_models(
        &self,
        target: &EndpointTarget,
    ) -> Result<Vec<provider::ProviderModel>, String> {
        let config = self.config_for(&target.account_id).await?;
        target
            .endpoint
            .provider(&config)?
            .models()
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn set_api_key<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: ApiKeyUpdate,
    ) -> Result<(), String> {
        if update.api_key.is_empty() {
            return Err("API key cannot be empty".to_owned());
        }
        let target = &update.target;
        self.require_account(&target.account_id).await?;
        credentials::save(target.endpoint, &target.account_id, &update.api_key)?;
        emit_config_changed(app, &target.account_id)
    }

    pub async fn clear_api_key<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        target: EndpointTarget,
    ) -> Result<(), String> {
        self.require_account(&target.account_id).await?;
        credentials::clear(target.endpoint, &target.account_id)?;
        emit_config_changed(app, &target.account_id)
    }

    pub async fn clear_embedding_endpoint<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        account_id: &str,
    ) -> Result<(), String> {
        self.require_account(account_id).await?;
        let id = account_id.to_owned();
        self.storage
            .run(move |connection| {
                AccountAiConfigRepository::set_embedding_base_url(connection, &id, None)
            })
            .await
            .map_err(|error| error.to_string())?;
        credentials::clear(AiEndpoint::Embedding, account_id)?;
        emit_config_changed(app, account_id)
    }

    pub async fn set_enabled<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: EnabledUpdate,
    ) -> Result<(), String> {
        let id = update.account_id.clone();
        let enabled = update.enabled;
        self.storage
            .run(move |connection| AccountAiConfigRepository::set_enabled(connection, &id, enabled))
            .await
            .map_err(|error| error.to_string())?;
        self.sync_enabled_index_state(&update.account_id, enabled)?;
        emit_config_changed(app, &update.account_id)
    }

    fn sync_enabled_index_state(&self, account_id: &str, enabled: bool) -> Result<(), String> {
        if enabled {
            return self.clear_index_state(account_id);
        }
        self.clear_index_error(account_id)?;
        self.set_index_state(account_id, IndexState::Unavailable)
    }

    pub async fn set_base_url<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: BaseUrlUpdate,
    ) -> Result<(), String> {
        let root = provider::api_root(&update.base_url)?.to_string();
        let target = update.target.clone();
        self.storage
            .run(move |connection| save_endpoint_root(connection, &target, &root))
            .await
            .map_err(|error| error.to_string())?;
        emit_config_changed(app, &update.target.account_id)
    }

    pub async fn set_chat_model<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: ChatModelUpdate,
    ) -> Result<(), String> {
        let id = update.account_id.clone();
        let model = update.model;
        self.storage
            .run(move |connection| {
                AccountAiConfigRepository::set_chat_model(connection, &id, model.as_deref())
            })
            .await
            .map_err(|error| error.to_string())?;
        emit_config_changed(app, &update.account_id)
    }

    pub async fn set_thinking<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: ThinkingUpdate,
    ) -> Result<(), String> {
        let id = update.account_id.clone();
        let level = update.level;
        self.storage
            .run(move |connection| {
                AccountAiConfigRepository::set_thinking_level(connection, &id, level)
            })
            .await
            .map_err(|error| error.to_string())?;
        emit_config_changed(app, &update.account_id)
    }

    pub async fn set_thinking_budget<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: ThinkingBudgetUpdate,
    ) -> Result<(), String> {
        THINKING_BUDGET_RANGE.check_when_set(update.tokens)?;
        let id = update.account_id.clone();
        let tokens = update.tokens;
        self.storage
            .run(move |connection| {
                AccountAiConfigRepository::set_thinking_budget_tokens(connection, &id, tokens)
            })
            .await
            .map_err(|error| error.to_string())?;
        emit_config_changed(app, &update.account_id)
    }

    pub async fn set_context_window<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: TokenCountUpdate,
    ) -> Result<(), String> {
        CONTEXT_WINDOW_RANGE.check(update.tokens)?;
        let id = update.account_id.clone();
        let tokens = update.tokens;
        self.storage
            .run(move |connection| {
                AccountAiConfigRepository::set_context_window_tokens(connection, &id, tokens)
            })
            .await
            .map_err(|error| error.to_string())?;
        emit_config_changed(app, &update.account_id)
    }

    pub async fn set_embedding_model<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        update: EmbeddingModelUpdate,
    ) -> Result<(), String> {
        let id = update.account_id.clone();
        let model = update.model;
        let dimensions = update.dimensions;
        self.storage
            .run(move |connection| {
                let transaction = connection.unchecked_transaction()?;
                crate::storage::EmbeddingRepository::drop(&transaction, &id)?;
                crate::storage::EmbeddingRepository::create(&transaction, &id, dimensions)?;
                AccountAiConfigRepository::set_embedding_model(
                    &transaction,
                    &id,
                    crate::storage::EmbeddingModelSpec {
                        model: &model,
                        dimensions: dimensions,
                    },
                )?;
                AccountAiConfigRepository::set_index_paused(&transaction, &id, false)?;
                transaction.commit()
            })
            .await
            .map_err(|error| error.to_string())?;
        emit_config_changed(app, &update.account_id)
    }

    pub async fn select_embedding_model<R: Runtime>(
        &self,
        context: index::IndexContext<R>,
        request: SelectEmbeddingRequest,
    ) -> Result<(), String> {
        let vector = self
            .embedding_provider(&request.account_id)
            .await?
            .embed(
                &request.model,
                vec!["LatentMail embedding validation".to_owned()],
            )
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .next()
            .ok_or_else(|| "Provider returned no embedding".to_owned())?;
        if vector.is_empty() {
            return Err("Provider returned an empty embedding".to_owned());
        }
        let dimensions = i64::try_from(vector.len())
            .map_err(|_| "Embedding dimension is too large".to_owned())?;
        self.begin_reconfiguration(&request.account_id)?;
        context.sync.cancel_embedding(&request.account_id).await;
        let queued_context = context.clone();
        let queued_account = request.account_id.clone();
        let model = request.model;
        let queued = context
            .sync
            .enqueue_embedding(
                crate::sync::EmbeddingJob {
                    account_id: &request.account_id,
                    description: "Change embedding model".to_owned(),
                },
                async move {
                    let changed = queued_context
                        .service
                        .set_embedding_model(
                            &queued_context.app,
                            EmbeddingModelUpdate {
                                account_id: queued_account.clone(),
                                model: model,
                                dimensions: dimensions,
                            },
                        )
                        .await;
                    queued_context
                        .service
                        .finish_reconfiguration(&queued_account)?;
                    changed?;
                    index::enqueue(queued_context, queued_account).await
                },
            )
            .await
            .map_err(|error| error.to_string());
        if queued.is_err() {
            self.finish_reconfiguration(&request.account_id)?;
        }
        queued
    }

    pub fn storage(&self) -> Storage {
        self.storage.clone()
    }
    pub fn begin_removal(&self, account_id: &str) -> Result<(), String> {
        self.removing.insert(account_id)?;
        self.session.clear_account(account_id)
    }
    pub fn is_removing(&self, account_id: &str) -> Result<bool, String> {
        self.removing.contains(account_id)
    }
    pub fn begin_reconfiguration(&self, account_id: &str) -> Result<(), String> {
        self.reconfiguring.insert(account_id)
    }
    pub fn finish_reconfiguration(&self, account_id: &str) -> Result<(), String> {
        self.reconfiguring.remove(account_id)
    }
    pub fn is_reconfiguring(&self, account_id: &str) -> Result<bool, String> {
        self.reconfiguring.contains(account_id)
    }
    pub fn index_error(&self, account_id: &str) -> Result<Option<String>, String> {
        self.index_errors.get(account_id)
    }
    pub fn set_index_error(&self, account_id: &str, error: String) -> Result<(), String> {
        self.index_errors.insert(account_id, error)?;
        self.set_index_state(account_id, IndexState::Interrupted)
    }
    pub fn clear_index_error(&self, account_id: &str) -> Result<(), String> {
        self.index_errors.remove(account_id)
    }
    pub fn index_state(&self, account_id: &str) -> Result<Option<IndexState>, String> {
        self.index_states.get(account_id)
    }
    pub fn set_index_state(&self, account_id: &str, state: IndexState) -> Result<(), String> {
        self.index_states.insert(account_id, state)
    }
    pub fn clear_index_state(&self, account_id: &str) -> Result<(), String> {
        self.index_states.remove(account_id)
    }
    pub async fn index_ready(&self, account_id: &str) -> Result<bool, String> {
        if self.is_removing(account_id)? || self.is_reconfiguring(account_id)? {
            return Ok(false);
        }
        let config = self.config_for(account_id).await?;
        if self.needs_rebuild(account_id).await? {
            return Ok(false);
        }
        let embedding_endpoint = AiEndpoint::serving_embeddings(&config);
        let has_embedding_root = embedding_endpoint.configured_root(&config).is_some();
        Ok(config.enabled
            && !config.index_paused
            && has_embedding_root
            && config.embedding_model.is_some()
            && config.embedding_dimensions.is_some())
    }
    pub async fn needs_rebuild(&self, account_id: &str) -> Result<bool, String> {
        let id = account_id.to_owned();
        self.storage
            .run(move |connection| {
                crate::storage::EmbeddingRepository::needs_rebuild(connection, &id)
            })
            .await
            .map_err(|error| error.to_string())
    }
}

fn save_endpoint_root(
    connection: &rusqlite::Connection,
    target: &EndpointTarget,
    root: &str,
) -> rusqlite::Result<()> {
    let account_id = target.account_id.as_str();
    match target.endpoint {
        AiEndpoint::Shared => AccountAiConfigRepository::set_base_url(connection, account_id, root),
        AiEndpoint::Embedding => {
            AccountAiConfigRepository::set_embedding_base_url(connection, account_id, Some(root))
        }
    }
}

fn has_api_key(endpoint: AiEndpoint, account_id: &str) -> bool {
    credentials::load(endpoint, account_id)
        .unwrap_or(None)
        .is_some()
}

fn build_config_dto(
    account: crate::storage::Account,
    lookup: &HashMap<String, crate::storage::AccountAiConfig>,
) -> AiConfigDto {
    let config = lookup.get(&account.id);
    AiConfigDto {
        has_api_key: has_api_key(AiEndpoint::Shared, &account.id),
        has_embedding_api_key: has_api_key(AiEndpoint::Embedding, &account.id),
        account_id: account.id,
        email: account.email,
        display_name: account.display_name,
        enabled: config.is_some_and(|value| value.enabled),
        base_url: config.and_then(|value| value.base_url.clone()),
        embedding_base_url: config.and_then(|value| value.embedding_base_url.clone()),
        chat_model: config.and_then(|value| value.chat_model.clone()),
        embedding_model: config.and_then(|value| value.embedding_model.clone()),
        embedding_dimensions: config.and_then(|value| value.embedding_dimensions),
        index_paused: config.is_some_and(|value| value.index_paused),
        thinking_level: config.map_or(ThinkingLevel::None, |value| value.thinking_level),
        thinking_budget_tokens: config.and_then(|value| value.thinking_budget_tokens),
        context_window_tokens: config
            .map_or(DEFAULT_CONTEXT_WINDOW_TOKENS, |value| {
                value.context_window_tokens
            }),
    }
}

fn emit_config_changed<R: Runtime>(app: &AppHandle<R>, account_id: &str) -> Result<(), String> {
    app.emit(
        crate::events::AI_CONFIG,
        serde_json::json!({"accountId": account_id}),
    )
    .map_err(|error| error.to_string())
}

pub fn initialize<R: Runtime>(app: &AppHandle<R>, storage: Storage) -> Result<(), String> {
    let connection = storage.connection().map_err(|error| error.to_string())?;
    for config in AccountAiConfigRepository::list(&connection).map_err(|error| error.to_string())? {
        if let Some(dimensions) = config.embedding_dimensions {
            crate::storage::EmbeddingRepository::create(
                &connection,
                &config.account_id,
                dimensions,
            )
            .map_err(|error| error.to_string())?;
        }
    }
    app.manage(AiService::new(storage));
    Ok(())
}
