use rusqlite::{
    params,
    types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef},
    Connection, OptionalExtension, Result,
};
use serde::{Deserialize, Serialize};

pub const DEFAULT_CONTEXT_WINDOW_TOKENS: i64 = 32_768;
pub const MIN_CONTEXT_WINDOW_TOKENS: i64 = 16_384;
pub const MAX_CONTEXT_WINDOW_TOKENS: i64 = 1_048_576;
pub const MIN_THINKING_BUDGET_TOKENS: i64 = 1_024;
pub const MAX_THINKING_BUDGET_TOKENS: i64 = 131_072;
pub const LOW_THINKING_BUDGET_TOKENS: i64 = 1_024;
pub const MEDIUM_THINKING_BUDGET_TOKENS: i64 = 4_096;
pub const HIGH_THINKING_BUDGET_TOKENS: i64 = 8_192;
pub const XHIGH_THINKING_BUDGET_TOKENS: i64 = 16_384;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    #[default]
    None,
    Low,
    Medium,
    High,
    Xhigh,
}

impl ThinkingLevel {
    pub const ALL: [Self; 5] = [Self::None, Self::Low, Self::Medium, Self::High, Self::Xhigh];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
        }
    }

    pub fn default_budget_tokens(self) -> i64 {
        match self {
            Self::None => 0,
            Self::Low => LOW_THINKING_BUDGET_TOKENS,
            Self::Medium => MEDIUM_THINKING_BUDGET_TOKENS,
            Self::High => HIGH_THINKING_BUDGET_TOKENS,
            Self::Xhigh => XHIGH_THINKING_BUDGET_TOKENS,
        }
    }

    pub fn budget_tokens(self, budget_override: Option<i64>) -> i64 {
        if !self.is_on() {
            return 0;
        }
        budget_override.unwrap_or(self.default_budget_tokens())
    }

    pub fn widely_supported(self) -> Self {
        match self {
            Self::Xhigh => Self::High,
            other => other,
        }
    }

    pub fn is_on(self) -> bool {
        self != Self::None
    }

    pub fn from_stored(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.as_str() == stored)
    }
}

impl ToSql for ThinkingLevel {
    fn to_sql(&self) -> Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
    }
}

impl FromSql for ThinkingLevel {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let stored = value.as_str()?;
        Self::from_stored(stored).ok_or(FromSqlError::InvalidType)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountAiConfig {
    pub account_id: String,
    pub enabled: bool,
    pub index_paused: bool,
    pub base_url: Option<String>,
    pub embedding_base_url: Option<String>,
    pub chat_model: Option<String>,
    pub embedding_model: Option<String>,
    pub embedding_dimensions: Option<i64>,
    pub thinking_level: ThinkingLevel,
    pub thinking_budget_tokens: Option<i64>,
    pub context_window_tokens: i64,
}

pub struct EmbeddingModelSpec<'a> {
    pub model: &'a str,
    pub dimensions: i64,
}

pub struct AccountAiConfigRepository;

impl AccountAiConfigRepository {
    pub fn list(connection: &Connection) -> Result<Vec<AccountAiConfig>> {
        let mut statement = connection.prepare_cached("SELECT account_id,enabled,index_paused,base_url,embedding_base_url,chat_model,embedding_model,embedding_dimensions,thinking_level,thinking_budget_tokens,context_window_tokens FROM account_ai_config")?;
        statement.query_map([], config)?.collect()
    }

    pub fn get(connection: &Connection, account_id: &str) -> Result<Option<AccountAiConfig>> {
        let mut statement = connection.prepare_cached("SELECT account_id,enabled,index_paused,base_url,embedding_base_url,chat_model,embedding_model,embedding_dimensions,thinking_level,thinking_budget_tokens,context_window_tokens FROM account_ai_config WHERE account_id=?1")?;
        statement.query_row([account_id], config).optional()
    }

    pub fn ensure(connection: &Connection, account_id: &str) -> Result<()> {
        connection
            .prepare_cached("INSERT OR IGNORE INTO account_ai_config (account_id) VALUES (?1)")?
            .execute([account_id])?;
        Ok(())
    }

    pub fn set_enabled(connection: &Connection, account_id: &str, enabled: bool) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached("UPDATE account_ai_config SET enabled=?1 WHERE account_id=?2")?
            .execute(params![enabled, account_id])?;
        Ok(())
    }

    pub fn set_base_url(connection: &Connection, account_id: &str, base_url: &str) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached("UPDATE account_ai_config SET base_url=?1 WHERE account_id=?2")?
            .execute(params![base_url, account_id])?;
        Ok(())
    }

    pub fn set_embedding_base_url(
        connection: &Connection,
        account_id: &str,
        base_url: Option<&str>,
    ) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached(
                "UPDATE account_ai_config SET embedding_base_url=?1 WHERE account_id=?2",
            )?
            .execute(params![base_url, account_id])?;
        Ok(())
    }

    pub fn set_chat_model(
        connection: &Connection,
        account_id: &str,
        model: Option<&str>,
    ) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached("UPDATE account_ai_config SET chat_model=?1 WHERE account_id=?2")?
            .execute(params![model, account_id])?;
        Ok(())
    }

    pub fn set_embedding_model(
        connection: &Connection,
        account_id: &str,
        spec: EmbeddingModelSpec<'_>,
    ) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection.prepare_cached("UPDATE account_ai_config SET embedding_model=?1,embedding_dimensions=?2 WHERE account_id=?3")?.execute(params![spec.model, spec.dimensions, account_id])?;
        Ok(())
    }

    pub fn set_index_paused(connection: &Connection, account_id: &str, paused: bool) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached("UPDATE account_ai_config SET index_paused=?1 WHERE account_id=?2")?
            .execute(params![paused, account_id])?;
        Ok(())
    }

    pub fn set_thinking_level(
        connection: &Connection,
        account_id: &str,
        level: ThinkingLevel,
    ) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached("UPDATE account_ai_config SET thinking_level=?1 WHERE account_id=?2")?
            .execute(params![level, account_id])?;
        Ok(())
    }

    pub fn set_thinking_budget_tokens(
        connection: &Connection,
        account_id: &str,
        tokens: Option<i64>,
    ) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached(
                "UPDATE account_ai_config SET thinking_budget_tokens=?1 WHERE account_id=?2",
            )?
            .execute(params![tokens, account_id])?;
        Ok(())
    }

    pub fn set_context_window_tokens(
        connection: &Connection,
        account_id: &str,
        tokens: i64,
    ) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached(
                "UPDATE account_ai_config SET context_window_tokens=?1 WHERE account_id=?2",
            )?
            .execute(params![tokens, account_id])?;
        Ok(())
    }
}

fn config(row: &rusqlite::Row<'_>) -> Result<AccountAiConfig> {
    Ok(AccountAiConfig {
        account_id: row.get(0)?,
        enabled: row.get(1)?,
        index_paused: row.get(2)?,
        base_url: row.get(3)?,
        embedding_base_url: row.get(4)?,
        chat_model: row.get(5)?,
        embedding_model: row.get(6)?,
        embedding_dimensions: row.get(7)?,
        thinking_level: row.get(8)?,
        thinking_budget_tokens: row.get(9)?,
        context_window_tokens: row.get(10)?,
    })
}
