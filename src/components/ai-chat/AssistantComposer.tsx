import { useLayoutEffect, useRef, type KeyboardEvent, type RefObject } from 'react';
import { ArrowUp, Square } from 'lucide-react';
import { AssistantChatControls } from './AssistantChatControls';
import { TextArea } from '@/components/shared/TextArea';
import type { ThinkingLevel } from '@/lib/types/ipc';
import { isStreaming, QUESTION_LIMIT, useAssistantStore } from '@/stores/assistant';
import { ICON_SIZE } from '@/components/shared/icon-size';

const sendClass =
  'grid size-8 shrink-0 cursor-pointer place-items-center rounded-full focus-visible:outline-2 focus-visible:outline-primary';

function useAutoResizePrompt(promptRef: RefObject<HTMLTextAreaElement | null>, draft: string) {
  useLayoutEffect(() => {
    const prompt = promptRef.current;
    if (!prompt) return;
    prompt.style.height = 'auto';
    prompt.style.height = `${prompt.scrollHeight + prompt.offsetHeight - prompt.clientHeight}px`;
  }, [draft, promptRef]);
}

function ComposerActionButton({
  streaming,
  canSend,
  onSend,
  onStop,
}: {
  streaming: boolean;
  canSend: boolean;
  onSend: () => void;
  onStop: () => void;
}) {
  if (streaming) {
    return (
      <button
        type="button"
        aria-label="Stop answering"
        title="Stop answering"
        onClick={onStop}
        className={`${sendClass} bg-error-container text-on-error-container dark:bg-dark-error-container dark:text-dark-on-error-container`}
      >
        <Square aria-hidden="true" size={ICON_SIZE.sm} fill="currentColor" />
      </button>
    );
  }
  const enabledTone = canSend
    ? 'bg-primary text-on-primary dark:bg-dark-primary dark:text-dark-on-primary'
    : 'cursor-not-allowed bg-surface-container-high text-outline dark:bg-dark-surface-container-high dark:text-dark-outline';
  return (
    <button
      type="button"
      aria-label="Send question"
      title="Send question"
      disabled={!canSend}
      onClick={onSend}
      className={`${sendClass} ${enabledTone}`}
    >
      <ArrowUp aria-hidden="true" size={ICON_SIZE.base} />
    </button>
  );
}

function ComposerStatusBar({
  streaming,
  draftLength,
  over,
  canSend,
  onSend,
  onStop,
}: {
  streaming: boolean;
  draftLength: number;
  over: boolean;
  canSend: boolean;
  onSend: () => void;
  onStop: () => void;
}) {
  const counterTone = over
    ? 'font-bold text-error dark:text-dark-error'
    : 'text-on-surface-variant dark:text-dark-on-surface-variant';
  return (
    <div className="flex items-center gap-2">
      <span className="font-mono text-label-sm font-normal text-on-surface-variant dark:text-dark-on-surface-variant">
        {streaming ? 'Answering… · Esc stops' : 'Enter sends · Shift+Enter'}
      </span>
      <span
        data-testid="assistant-counter"
        className={`ml-auto font-mono text-label-sm tabular-nums ${counterTone}`}
      >
        {draftLength} / {QUESTION_LIMIT}
      </span>
      <ComposerActionButton
        streaming={streaming}
        canSend={canSend}
        onSend={onSend}
        onStop={onStop}
      />
    </div>
  );
}

function handlePromptKeyDown(
  event: KeyboardEvent<HTMLTextAreaElement>,
  actions: {
    canSend: boolean;
    onSend: () => void;
    historyPrevious: () => void;
    historyNext: () => void;
  },
) {
  if (event.key === 'Enter' && !event.shiftKey) {
    event.preventDefault();
    if (actions.canSend) actions.onSend();
    return;
  }
  if (event.key === 'ArrowUp') {
    event.preventDefault();
    actions.historyPrevious();
    return;
  }
  if (event.key === 'ArrowDown') {
    event.preventDefault();
    actions.historyNext();
  }
}

export function AssistantComposer({
  inputRef,
  defaultThinking = 'none',
}: {
  defaultThinking?: ThinkingLevel;
  inputRef?: RefObject<HTMLTextAreaElement | null>;
}) {
  const fallbackRef = useRef<HTMLTextAreaElement>(null);
  const promptRef = inputRef ?? fallbackRef;
  const draft = useAssistantStore((assistant) => assistant.draft);
  const messages = useAssistantStore((assistant) => assistant.messages);
  const setDraft = useAssistantStore((assistant) => assistant.setDraft);
  const ask = useAssistantStore((assistant) => assistant.ask);
  const stop = useAssistantStore((assistant) => assistant.stop);
  const historyPrevious = useAssistantStore((assistant) => assistant.historyPrevious);
  const historyNext = useAssistantStore((assistant) => assistant.historyNext);

  useAutoResizePrompt(promptRef, draft);

  const streaming = isStreaming(messages);
  const over = draft.length > QUESTION_LIMIT;
  const canSend = draft.trim().length > 0 && !over && !streaming;

  return (
    <div className="grid gap-1.5 border-t border-outline-variant px-3 pb-3 pt-2.5 dark:border-dark-outline-variant">
      <AssistantChatControls defaultThinking={defaultThinking} streaming={streaming} />
      <TextArea
        ref={promptRef}
        aria-label="Ask a question"
        placeholder="Ask a question…"
        spellCheck
        rows={1}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={(event) =>
          handlePromptKeyDown(event, {
            canSend: canSend,
            onSend: () => ask(draft),
            historyPrevious: historyPrevious,
            historyNext: historyNext,
          })
        }
        className="min-h-ai-prompt-min max-h-ai-prompt-max"
      />
      <ComposerStatusBar
        streaming={streaming}
        draftLength={draft.length}
        over={over}
        canSend={canSend}
        onSend={() => ask(draft)}
        onStop={stop}
      />
    </div>
  );
}
