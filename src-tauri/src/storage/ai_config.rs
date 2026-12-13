use rusqlite::{params, Connection, OptionalExtension, Result};

pub const DEFAULT_CONTEXT_WINDOW_TOKENS: i64 = 32_768;
pub const MIN_CONTEXT_WINDOW_TOKENS: i64 = 16_384;
pub const MAX_CONTEXT_WINDOW_TOKENS: i64 = 1_048_576;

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
    pub thinking_enabled: bool,
    pub context_window_tokens: i64,
}

pub struct EmbeddingModelSpec<'a> {
    pub model: &'a str,
    pub dimensions: i64,
}

pub struct AccountAiConfigRepository;

impl AccountAiConfigRepository {
    pub fn list(connection: &Connection) -> Result<Vec<AccountAiConfig>> {
        let mut statement = connection.prepare_cached("SELECT account_id,enabled,index_paused,base_url,embedding_base_url,chat_model,embedding_model,embedding_dimensions,thinking_enabled,context_window_tokens FROM account_ai_config")?;
        statement.query_map([], config)?.collect()
    }

    pub fn get(connection: &Connection, account_id: &str) -> Result<Option<AccountAiConfig>> {
        let mut statement = connection.prepare_cached("SELECT account_id,enabled,index_paused,base_url,embedding_base_url,chat_model,embedding_model,embedding_dimensions,thinking_enabled,context_window_tokens FROM account_ai_config WHERE account_id=?1")?;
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

    pub fn set_thinking_enabled(
        connection: &Connection,
        account_id: &str,
        enabled: bool,
    ) -> Result<()> {
        Self::ensure(connection, account_id)?;
        connection
            .prepare_cached("UPDATE account_ai_config SET thinking_enabled=?1 WHERE account_id=?2")?
            .execute(params![enabled, account_id])?;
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
        thinking_enabled: row.get(8)?,
        context_window_tokens: row.get(9)?,
    })
}
