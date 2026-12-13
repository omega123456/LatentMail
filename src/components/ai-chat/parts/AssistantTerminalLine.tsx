import { Info, Minus, TriangleAlert } from 'lucide-react';
import { ICON_SIZE } from '@/components/shared/icon-size';
import { AI_ERROR_COPY } from '@/lib/ai/tool-presentation';
import type { AiChatErrorKind } from '@/lib/types/ipc';
import type { AssistantOutcome } from '@/stores/assistant/parts';

const neutralLineClass =
  'flex items-start gap-1.75 text-label-md font-normal tracking-normal text-on-surface-variant dark:text-dark-on-surface-variant';

const alertLineClass =
  'flex items-start gap-1.75 text-label-md font-normal tracking-normal text-error dark:text-dark-error';

const answerNotices = {
  roundLimit: 'Stopped after 25 steps. Ask a narrower question to continue.',
  searchStalled: 'Repeated searches found no new messages. The answer uses the results so far.',
};

export function AssistantTerminalLine({
  outcome,
  errorKind,
  errorMessage,
  suppressFailureAlert = false,
  onRetry,
}: {
  outcome: AssistantOutcome;
  errorKind: AiChatErrorKind | null;
  errorMessage: string | null;
  suppressFailureAlert?: boolean;
  onRetry?: () => void;
}) {
  if (outcome === 'streaming' || outcome === 'complete') return null;

  if (outcome === 'stopped') {
    return (
      <div className={neutralLineClass}>
        <Minus aria-hidden="true" size={ICON_SIZE.sm} className="mt-0.5 shrink-0" />
        <span>Stopped</span>
      </div>
    );
  }

  if (outcome !== 'failed') {
    return (
      <div className={neutralLineClass}>
        <Info aria-hidden="true" size={ICON_SIZE.sm} className="mt-0.5 shrink-0" />
        <span>{answerNotices[outcome]}</span>
      </div>
    );
  }

  if (suppressFailureAlert) return null;

  const copy =
    errorKind !== null ? AI_ERROR_COPY[errorKind] : (errorMessage ?? AI_ERROR_COPY.providerError);

  return (
    <div role="alert" className={alertLineClass}>
      <TriangleAlert aria-hidden="true" size={ICON_SIZE.sm} className="mt-0.5 shrink-0" />
      <span className="flex flex-col gap-1">
        <span>{copy}</span>
        {onRetry && (
          <button
            type="button"
            onClick={onRetry}
            className="w-fit cursor-pointer text-label-md font-semibold tracking-normal text-primary focus-visible:outline-2 focus-visible:outline-primary dark:text-dark-primary"
          >
            Try again
          </button>
        )}
      </span>
    </div>
  );
}
