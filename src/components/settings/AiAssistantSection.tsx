import { useState } from 'react';
import { Select, type SelectOption } from '@/components/shared/Select';
import { errorMessageOr } from '@/lib/format/strings';
import { invoke } from '@/lib/ipc/commands';
import { SettingsDivider, SettingSwitch } from './primitives';
import { SettingRow } from './SettingRow';
import { SettingsSubsection } from './SettingsSection';
import { settingsTriggerClass } from './styles';

const TOKENS_16K = 16_384;
const TOKENS_32K = 32_768;
const TOKENS_64K = 65_536;
const TOKENS_128K = 131_072;
const TOKENS_256K = 262_144;

const CONTEXT_WINDOW_PRESETS: readonly { tokens: number; label: string }[] = [
  { tokens: TOKENS_16K, label: '16K tokens' },
  { tokens: TOKENS_32K, label: '32K tokens' },
  { tokens: TOKENS_64K, label: '64K tokens' },
  { tokens: TOKENS_128K, label: '128K tokens' },
  { tokens: TOKENS_256K, label: '256K tokens' },
];

export function contextWindowOptionsFor(currentTokens: number): SelectOption<string>[] {
  const hasPreset = CONTEXT_WINDOW_PRESETS.some((preset) => preset.tokens === currentTokens);
  const entries = hasPreset
    ? [...CONTEXT_WINDOW_PRESETS]
    : [
        ...CONTEXT_WINDOW_PRESETS,
        { tokens: currentTokens, label: `${currentTokens.toLocaleString()} tokens` },
      ].sort((first, second) => first.tokens - second.tokens);
  return entries.map((entry) => ({ value: String(entry.tokens), label: entry.label }));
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

function useAssistantSettingSaves(accountId: string, onChanged: () => void) {
  const [thinkingError, setThinkingError] = useState<string | null>(null);
  const [contextWindowError, setContextWindowError] = useState<string | null>(null);

  const saveThinking = async (enabled: boolean) => {
    try {
      await invoke('set_ai_thinking', { accountId: accountId, enabled: enabled });
      setThinkingError(null);
      onChanged();
    } catch (reason) {
      setThinkingError(errorMessageOr(reason, "Couldn't save Thinking setting."));
    }
  };

  const saveContextWindow = async (value: string) => {
    try {
      await invoke('set_ai_context_window', { accountId: accountId, tokens: Number(value) });
      setContextWindowError(null);
      onChanged();
    } catch (reason) {
      setContextWindowError(errorMessageOr(reason, "Couldn't save context window."));
    }
  };

  return { thinkingError, contextWindowError, saveThinking, saveContextWindow };
}

export function AiAssistantSection({
  accountId,
  accountEmail,
  thinkingEnabled,
  contextWindowTokens,
  onChanged,
}: {
  accountId: string;
  accountEmail: string;
  thinkingEnabled: boolean;
  contextWindowTokens: number;
  onChanged: () => void;
}) {
  const { thinkingError, contextWindowError, saveThinking, saveContextWindow } =
    useAssistantSettingSaves(accountId, onChanged);
  const options = contextWindowOptionsFor(contextWindowTokens);

  return (
    <SettingsSubsection title="Assistant" description="How the assistant works for this account.">
      <div className="flex flex-col">
        <div>
          <SettingRow
            label="Thinking"
            description="Let the model think before it answers and stream its thinking into the chat. Slower. Some models don't return it."
          >
            <SettingSwitch
              checked={thinkingEnabled}
              onChange={(enabled) => void saveThinking(enabled)}
              label={`Thinking for ${accountEmail}`}
            />
          </SettingRow>
          <RowError message={thinkingError} />
        </div>
        <SettingsDivider />
        <div>
          <SettingRow
            label="Context window"
            description="How much of the conversation and fetched mail the assistant keeps in view. Match your model's loaded context length. Applies to the next question."
          >
            <Select
              ariaLabel={`Context window for ${accountEmail}`}
              value={String(contextWindowTokens)}
              onChange={(value) => void saveContextWindow(value)}
              options={options}
              className={settingsTriggerClass}
            />
          </SettingRow>
          <RowError message={contextWindowError} />
        </div>
      </div>
    </SettingsSubsection>
  );
}
