import { useState } from 'react';
import { Select } from '@/components/shared/Select';
import { THINKING_LEVEL_OPTIONS } from '@/lib/ai/thinking-level';
import { errorMessageOr } from '@/lib/format/strings';
import { invoke } from '@/lib/ipc/commands';
import type { ThinkingLevel } from '@/lib/types/ipc';
import { SettingsDivider } from './primitives';
import { SettingRow } from './SettingRow';
import { SettingSaveField } from './SettingSaveField';
import { SettingsSubsection } from './SettingsSection';
import { settingsTriggerClass } from './styles';

const WHOLE_NUMBER_PATTERN = /^\d+$/;
const NOT_A_TOKEN_COUNT = 'Enter a whole number of tokens.';
const LEVEL_DEFAULT_PLACEHOLDER = 'Level default';

type TokenCountDraft<Tokens> = { valid: true; tokens: Tokens } | { valid: false };

const INVALID_DRAFT = { valid: false } as const;

function parseTokenCount(draft: string): TokenCountDraft<number> {
  const trimmed = draft.trim();
  if (!WHOLE_NUMBER_PATTERN.test(trimmed)) return INVALID_DRAFT;
  return { valid: true, tokens: Number(trimmed) };
}

function parseOptionalTokenCount(draft: string): TokenCountDraft<number | null> {
  if (draft.trim() === '') return { valid: true, tokens: null };
  return parseTokenCount(draft);
}

function draftOf(tokens: number | null): string {
  if (tokens === null) return '';
  return String(tokens);
}

function useSettingSave({
  failureMessage,
  onChanged,
}: {
  failureMessage: string;
  onChanged: () => void;
}) {
  const [error, setError] = useState<string | null>(null);

  const save = async (write: () => Promise<void>) => {
    try {
      await write();
      setError(null);
      onChanged();
    } catch (reason) {
      setError(errorMessageOr(reason, failureMessage));
    }
  };

  return { error: error, setError: setError, save: save };
}

function RowError({ message }: { message: string | null }) {
  if (message === null) return null;
  return (
    <p
      role="alert"
      className="pb-2 text-settings-desc text-settings-error dark:text-dark-settings-error"
    >
      {message}
    </p>
  );
}

function ThinkingLevelRow({
  accountId,
  accountEmail,
  thinkingLevel,
  onChanged,
}: {
  accountId: string;
  accountEmail: string;
  thinkingLevel: ThinkingLevel;
  onChanged: () => void;
}) {
  const setting = useSettingSave({
    failureMessage: "Couldn't save Thinking setting.",
    onChanged: onChanged,
  });

  const saveLevel = (level: ThinkingLevel) =>
    setting.save(() => invoke('set_ai_thinking', { accountId: accountId, level: level }));

  return (
    <div>
      <SettingRow
        label="Thinking"
        description="How much the model thinks before it answers. Its thinking streams into the chat. Higher is slower. Some models ignore this."
      >
        <Select
          ariaLabel={`Thinking for ${accountEmail}`}
          value={thinkingLevel}
          onChange={(level) => void saveLevel(level)}
          options={THINKING_LEVEL_OPTIONS}
          className={settingsTriggerClass}
        />
      </SettingRow>
      <RowError message={setting.error} />
    </div>
  );
}

function TokenCountRow<Tokens extends number | null>({
  label,
  description,
  fieldLabel,
  tokens,
  placeholder,
  parseDraft,
  failureMessage,
  saveTokens,
  onChanged,
}: {
  label: string;
  description: string;
  fieldLabel: string;
  tokens: Tokens;
  placeholder?: string;
  parseDraft: (draft: string) => TokenCountDraft<Tokens>;
  failureMessage: string;
  saveTokens: (tokens: Tokens) => Promise<void>;
  onChanged: () => void;
}) {
  const [draft, setDraft] = useState(draftOf(tokens));
  const setting = useSettingSave({ failureMessage: failureMessage, onChanged: onChanged });

  const save = () => {
    const parsed = parseDraft(draft);
    if (!parsed.valid) {
      setting.setError(NOT_A_TOKEN_COUNT);
      return;
    }
    void setting.save(() => saveTokens(parsed.tokens));
  };

  return (
    <SettingRow label={label} description={description}>
      <SettingSaveField
        label={fieldLabel}
        draft={draft}
        error={setting.error}
        inputMode="numeric"
        placeholder={placeholder}
        onChange={setDraft}
        onSave={save}
      />
    </SettingRow>
  );
}

export function AiAssistantSection({
  accountId,
  accountEmail,
  thinkingLevel,
  thinkingBudgetTokens,
  contextWindowTokens,
  onChanged,
}: {
  accountId: string;
  accountEmail: string;
  thinkingLevel: ThinkingLevel;
  thinkingBudgetTokens: number | null;
  contextWindowTokens: number;
  onChanged: () => void;
}) {
  return (
    <SettingsSubsection title="Assistant" description="How the assistant works for this account.">
      <div className="flex flex-col">
        <ThinkingLevelRow
          accountId={accountId}
          accountEmail={accountEmail}
          thinkingLevel={thinkingLevel}
          onChanged={onChanged}
        />
        <SettingsDivider />
        <TokenCountRow
          label="Thinking budget"
          description="Leave empty and each level uses its own budget, larger at higher levels. A number here replaces it at every level and can cut thinking short on some models. Never more than a quarter of the context window."
          fieldLabel={`Thinking budget for ${accountEmail}`}
          tokens={thinkingBudgetTokens}
          placeholder={LEVEL_DEFAULT_PLACEHOLDER}
          parseDraft={parseOptionalTokenCount}
          failureMessage="Couldn't save thinking budget."
          saveTokens={(tokens) =>
            invoke('set_ai_thinking_budget', { accountId: accountId, tokens: tokens })
          }
          onChanged={onChanged}
        />
        <SettingsDivider />
        <TokenCountRow
          label="Context window"
          description="Tokens of conversation and fetched mail the assistant keeps in view. Match your model's loaded context length. Applies to the next question."
          fieldLabel={`Context window for ${accountEmail}`}
          tokens={contextWindowTokens}
          parseDraft={parseTokenCount}
          failureMessage="Couldn't save context window."
          saveTokens={(tokens) =>
            invoke('set_ai_context_window', { accountId: accountId, tokens: tokens })
          }
          onChanged={onChanged}
        />
      </div>
    </SettingsSubsection>
  );
}
