import { useEffect, useState } from 'react';
import {
  differenceInMilliseconds,
  differenceInSeconds,
  getTime,
  secondsToMilliseconds,
} from 'date-fns';
import { ChevronDown, ListCollapse, LoaderCircle, Scissors, TriangleAlert } from 'lucide-react';
import { ICON_SIZE } from '@/components/shared/icon-size';
import { AI_ERROR_COPY } from '@/lib/ai/tool-presentation';
import { formatShortDuration } from '@/lib/format/duration';
import type { AssistantCompactionPart } from '@/stores/assistant/parts';

const ELAPSED_POLL_INTERVAL_MS = secondsToMilliseconds(1);

const labelClass = 'font-mono text-label-sm uppercase tracking-wider';
const metaClass = 'font-mono text-label-sm tabular-nums';

function Hairline() {
  return (
    <span
      aria-hidden="true"
      className="h-px flex-1 bg-outline-variant dark:bg-dark-outline-variant"
    />
  );
}

function RunningCompaction({ startedAtMillis }: { startedAtMillis: number }) {
  const [nowMillis, setNowMillis] = useState(() => getTime(new Date()));

  useEffect(() => {
    const timer = window.setInterval(() => {
      setNowMillis(getTime(new Date()));
    }, ELAPSED_POLL_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, []);

  const elapsedSeconds = differenceInSeconds(nowMillis, startedAtMillis);
  const elapsedMillis = differenceInMilliseconds(nowMillis, startedAtMillis);

  return (
    <div className="flex items-center gap-2 text-on-surface-variant dark:text-dark-on-surface-variant">
      <LoaderCircle
        aria-hidden="true"
        size={ICON_SIZE.sm}
        className="shrink-0 text-primary motion-safe:animate-spin dark:text-dark-primary"
      />
      <span className={labelClass}>Summarising earlier messages…</span>
      {elapsedSeconds >= 1 && (
        <span className={metaClass}>{formatShortDuration(elapsedMillis)}</span>
      )}
      <Hairline />
    </div>
  );
}

function FallbackCompaction() {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-2 text-on-warning-container dark:text-dark-on-warning-container">
        <Scissors aria-hidden="true" size={ICON_SIZE.sm} className="shrink-0" />
        <span className={labelClass}>Shortened without a summary</span>
        <Hairline />
      </div>
      <span className="pl-5.5 text-label-md font-normal tracking-normal text-on-surface-variant dark:text-dark-on-surface-variant">
        Older tool results were cut to one line and the oldest exchanges were dropped.
      </span>
    </div>
  );
}

function FailedCompaction() {
  return (
    <div
      role="alert"
      className="flex items-start gap-1.75 text-label-md font-normal tracking-normal text-error dark:text-dark-error"
    >
      <TriangleAlert aria-hidden="true" size={ICON_SIZE.sm} className="mt-0.5 shrink-0" />
      <span>{AI_ERROR_COPY.contextExceeded}</span>
    </div>
  );
}

export function AssistantCompactionMarker({
  part,
  disclosureKey,
  expandedOverride,
  onToggle,
}: {
  part: AssistantCompactionPart;
  disclosureKey: string;
  expandedOverride: boolean | undefined;
  onToggle: (key: string, currentExpanded: boolean) => void;
}) {
  if (part.status === 'running') {
    return <RunningCompaction startedAtMillis={part.startedAtMillis} />;
  }
  if (part.status === 'fallback') {
    return <FallbackCompaction />;
  }
  if (part.status === 'failed') {
    return <FailedCompaction />;
  }
  const expanded = expandedOverride ?? false;
  const hasCounts = part.messagesBefore !== null && part.messagesAfter !== null;

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center gap-2 text-on-surface-variant dark:text-dark-on-surface-variant">
        <ListCollapse aria-hidden="true" size={ICON_SIZE.sm} className="shrink-0" />
        <span className={labelClass}>Earlier messages summarised</span>
        {hasCounts && (
          <span className={metaClass}>
            {part.messagesBefore} → {part.messagesAfter}
          </span>
        )}
        <Hairline />
      </div>
      {part.summary !== null && (
        <>
          <button
            type="button"
            aria-expanded={expanded}
            onClick={() => onToggle(disclosureKey, expanded)}
            className="ml-5.5 inline-flex w-fit cursor-pointer items-center gap-1.25 rounded-chip px-1 py-0.5 text-label-md font-semibold tracking-normal text-primary focus-visible:outline-2 focus-visible:outline-primary dark:text-dark-primary"
          >
            <ChevronDown
              aria-hidden="true"
              size={ICON_SIZE.sm}
              className={expanded ? 'shrink-0' : 'shrink-0 -rotate-90'}
            />
            View summary
          </button>
          {expanded && (
            <div className="ml-5.5 rounded-chip bg-surface-container-low px-2.5 py-2 text-snippet whitespace-pre-wrap text-on-surface-variant dark:bg-dark-surface-container-low dark:text-dark-on-surface-variant">
              {part.summary}
            </div>
          )}
        </>
      )}
    </div>
  );
}
