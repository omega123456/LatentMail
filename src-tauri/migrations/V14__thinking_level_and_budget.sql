ALTER TABLE account_ai_config ADD COLUMN thinking_level TEXT NOT NULL DEFAULT 'none' CHECK (thinking_level IN ('none', 'low', 'medium', 'high'));
ALTER TABLE account_ai_config ADD COLUMN thinking_budget_tokens INTEGER NOT NULL DEFAULT 4096;
UPDATE account_ai_config SET thinking_level = 'medium' WHERE thinking_enabled = 1;
ALTER TABLE account_ai_config DROP COLUMN thinking_enabled;
