CREATE TABLE account_ai_config_rebuild (
  account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  enabled INTEGER NOT NULL DEFAULT 0,
  index_paused INTEGER NOT NULL DEFAULT 0,
  base_url TEXT,
  chat_model TEXT,
  embedding_model TEXT,
  embedding_dimensions INTEGER,
  context_window_tokens INTEGER NOT NULL DEFAULT 32768,
  embedding_base_url TEXT,
  thinking_level TEXT NOT NULL DEFAULT 'none' CHECK (thinking_level IN ('none', 'low', 'medium', 'high', 'xhigh')),
  thinking_budget_tokens INTEGER
);
INSERT INTO account_ai_config_rebuild (
  account_id, enabled, index_paused, base_url, chat_model, embedding_model, embedding_dimensions,
  context_window_tokens, embedding_base_url, thinking_level, thinking_budget_tokens
)
SELECT
  account_id, enabled, index_paused, base_url, chat_model, embedding_model, embedding_dimensions,
  context_window_tokens, embedding_base_url, thinking_level, NULLIF(thinking_budget_tokens, 4096)
FROM account_ai_config;
DROP TABLE account_ai_config;
ALTER TABLE account_ai_config_rebuild RENAME TO account_ai_config;
