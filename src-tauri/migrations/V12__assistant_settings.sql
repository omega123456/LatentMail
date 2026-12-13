ALTER TABLE account_ai_config ADD COLUMN thinking_enabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE account_ai_config ADD COLUMN context_window_tokens INTEGER NOT NULL DEFAULT 32768;
