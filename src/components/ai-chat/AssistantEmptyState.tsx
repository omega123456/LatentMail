import type { AiIndexStatus } from '@/lib/types/ipc';

export const ASSISTANT_EXAMPLES_NO_THREAD = [
  'Summarise unread mail from this week',
  'Find the latest invoice',
  'Who emailed me most this month?',
];

export const ASSISTANT_EXAMPLES_WITH_THREAD = [
  'Summarise this thread',
  'Who else is on this thread?',
  'Find more mail from this sender',
];

export const ASSISTANT_EXAMPLES_WITH_ATTACHMENTS = [
  'Summarise this thread',
  'What do the attachments say?',
  'Find more mail from this sender',
];

const USABLE_INDEX_STATES: ReadonlySet<AiIndexStatus['state']> = new Set(['complete', 'partial']);

const IN_PROGRESS_INDEX_STATES: ReadonlySet<AiIndexStatus['state']> = new Set([
  'building',
  'preparing',
  'paused',
  'interrupted',
]);

const exampleClass =
  'cursor-pointer rounded-control border border-outline-variant bg-surface-container-low px-2.5 py-2 text-left text-body-sm hover:bg-surface-container focus-visible:outline-2 focus-visible:outline-primary dark:border-dark-outline-variant dark:bg-dark-surface-container-low dark:hover:bg-dark-surface-container';

const settingsActionClass =
  'w-fit cursor-pointer text-label-md font-semibold tracking-normal text-primary focus-visible:outline-2 focus-visible:outline-primary dark:text-dark-primary';

export function examplePromptsFor(
  hasOpenThread: boolean,
  openThreadHasAttachments: boolean,
): string[] {
  if (!hasOpenThread) return ASSISTANT_EXAMPLES_NO_THREAD;
  return openThreadHasAttachments
    ? ASSISTANT_EXAMPLES_WITH_ATTACHMENTS
    : ASSISTANT_EXAMPLES_WITH_THREAD;
}

function IndexHint({
  status,
  onOpenAiSettings,
}: {
  status: AiIndexStatus | undefined;
  onOpenAiSettings?: () => void;
}) {
  if (status !== undefined && USABLE_INDEX_STATES.has(status.state)) return null;

  if (status !== undefined && IN_PROGRESS_INDEX_STATES.has(status.state)) {
    return (
      <span className="text-label-md font-normal tracking-normal text-on-surface-variant dark:text-dark-on-surface-variant">
        Semantic search is off until indexing finishes ({status.indexedMessages.toLocaleString()} of{' '}
        {status.totalEligibleMessages.toLocaleString()} messages). Searches use keyword search until
        then.
      </span>
    );
  }

  const copy =
    status?.state === 'needsRebuild'
      ? 'Semantic search needs a rebuild. Searches use keyword search until then.'
      : 'Semantic search is off. Start the index in AI settings to turn it on.';

  return (
    <span className="flex flex-col gap-1 text-label-md font-normal tracking-normal text-on-surface-variant dark:text-dark-on-surface-variant">
      <span>{copy}</span>
      {onOpenAiSettings && (
        <button type="button" onClick={onOpenAiSettings} className={settingsActionClass}>
          Open AI settings
        </button>
      )}
    </span>
  );
}

export function AssistantEmptyState({
  indexStatus,
  hasOpenThread = false,
  openThreadHasAttachments = false,
  onSelect,
  onOpenAiSettings,
}: {
  indexStatus?: AiIndexStatus;
  hasOpenThread?: boolean;
  openThreadHasAttachments?: boolean;
  onSelect: (question: string) => void;
  onOpenAiSettings?: () => void;
}) {
  const examples = examplePromptsFor(hasOpenThread, openThreadHasAttachments);
  return (
    <div className="grid gap-2">
      <span className="text-title-lg">Ask about your inbox</span>
      <span className="text-label-md font-normal tracking-normal text-on-surface-variant dark:text-dark-on-surface-variant">
        The assistant searches your mail as it answers and shows each step.
      </span>
      <IndexHint status={indexStatus} onOpenAiSettings={onOpenAiSettings} />
      <div className="mt-1 grid gap-1.5">
        {examples.map((example) => (
          <button
            key={example}
            type="button"
            onClick={() => onSelect(example)}
            className={exampleClass}
          >
            {example}
          </button>
        ))}
      </div>
    </div>
  );
}
