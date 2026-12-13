import { SettingSwitch } from '@/components/settings/primitives';
import type { AiChatContextUsage } from '@/lib/types/ipc';
import { useAssistantStore } from '@/stores/assistant';

const FULL_WINDOW = 100;
const WARNING_PERCENT = 90;
const tokenCount = new Intl.NumberFormat();

function usagePercent(usage: AiChatContextUsage) {
  return (usage.inputTokens / usage.contextWindowTokens) * FULL_WINDOW;
}

function ContextReading({ usage }: { usage: AiChatContextUsage | null }) {
  if (!usage) return <span>Context unavailable</span>;
  const percent = usagePercent(usage);
  const filled = Math.min(percent, FULL_WINDOW);
  const estimate = usage.estimated ? '≈' : '';
  const input = tokenCount.format(usage.inputTokens);
  const limit = tokenCount.format(usage.contextWindowTokens);
  const source = usage.estimated ? 'Estimated' : 'Reported';
  const description = `${source} last input: ${input} of ${limit} configured tokens`;
  return (
    <details className="group relative ml-auto">
      <summary
        aria-description={description}
        className="flex cursor-pointer list-none items-center gap-1.5 rounded-sm tabular-nums focus-visible:outline-2 focus-visible:outline-primary"
      >
        <svg
          aria-hidden="true"
          viewBox="0 0 20 20"
          className="size-4 -rotate-90 fill-none stroke-current stroke-3"
        >
          <circle cx="10" cy="10" r="8" className="opacity-25" />
          <circle
            cx="10"
            cy="10"
            r="8"
            pathLength={FULL_WINDOW}
            strokeDasharray={`${filled} ${FULL_WINDOW}`}
            className="text-primary dark:text-dark-primary"
          />
        </svg>
        Context {estimate}
        {Math.round(percent)}% used
        <span
          aria-hidden="true"
          className="absolute bottom-full right-0 z-10 hidden w-max max-w-60 rounded bg-on-surface p-2 text-label-sm text-surface shadow-md group-open:block group-hover:block group-focus-within:block dark:bg-dark-on-surface dark:text-dark-surface"
        >
          {description}
        </span>
      </summary>
    </details>
  );
}

function ContextWarning({ usage }: { usage: AiChatContextUsage | null }) {
  const newChat = useAssistantStore((assistant) => assistant.newChat);
  if (!usage) return null;
  if (usagePercent(usage) < WARNING_PERCENT) return null;
  return (
    <div className="flex flex-wrap items-center justify-between gap-1 rounded-sm bg-warning-container px-2 py-1 text-label-md text-on-warning-container dark:bg-dark-warning-container dark:text-dark-on-warning-container">
      Near the context limit
      <button type="button" className="cursor-pointer underline" onClick={newChat}>
        Start a new chat
      </button>
    </div>
  );
}

export function AssistantChatControls({
  defaultThinking,
  streaming,
}: {
  defaultThinking: boolean;
  streaming: boolean;
}) {
  const usage = useAssistantStore((assistant) => assistant.contextUsage);
  const override = useAssistantStore((assistant) => assistant.thinkingOverride);
  const setThinking = useAssistantStore((assistant) => assistant.setThinkingOverride);
  const enabled = override ?? defaultThinking;
  const hint = streaming
    ? 'Thinking is locked while answering.'
    : 'For this chat only. The model may ignore this preference.';
  return (
    <>
      <ContextWarning usage={usage} />
      <div className="flex flex-wrap items-center justify-between gap-2 text-label-md text-on-surface-variant dark:text-dark-on-surface-variant">
        <label title={hint} className="flex items-center gap-1.5 has-disabled:opacity-60">
          <SettingSwitch
            label="Thinking"
            checked={enabled}
            disabled={streaming}
            onChange={setThinking}
          />
          Thinking {enabled ? 'On' : 'Off'}
        </label>
        <ContextReading usage={usage} />
      </div>
    </>
  );
}
