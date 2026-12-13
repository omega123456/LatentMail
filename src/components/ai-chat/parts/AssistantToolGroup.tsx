import { ChevronDown, LoaderCircle } from 'lucide-react';
import { ICON_SIZE } from '@/components/shared/icon-size';
import { formatShortDuration } from '@/lib/format/duration';
import { formatCount } from '@/lib/format/strings';
import type { AssistantToolCallPart, DisclosureOverrides } from '@/stores/assistant/parts';
import { AssistantToolRow } from './AssistantToolRow';

const AUTO_COLLAPSE_THRESHOLD = 3;

const headerButtonClass =
  'flex w-full cursor-pointer items-center gap-1.75 rounded-chip px-1 py-0.75 text-left text-on-surface-variant hover:bg-surface-container-low focus-visible:outline-2 focus-visible:outline-primary dark:text-dark-on-surface-variant dark:hover:bg-dark-surface-container-low';

function groupDurationMillis(rows: AssistantToolCallPart[]): number | null {
  const durations = rows
    .map((row) => row.durationMillis)
    .filter((value): value is number => value !== null);
  if (durations.length === 0) return null;
  return Math.max(...durations);
}

function GroupHeaderMeta({
  isRunning,
  durationMillis,
}: {
  isRunning: boolean;
  durationMillis: number | null;
}) {
  if (isRunning) {
    return (
      <LoaderCircle
        aria-hidden="true"
        size={ICON_SIZE.sm}
        className="shrink-0 text-primary motion-safe:animate-spin dark:text-dark-primary"
      />
    );
  }
  if (durationMillis === null) return null;
  return (
    <span className="shrink-0 font-mono text-label-sm tabular-nums text-on-surface-variant dark:text-dark-on-surface-variant">
      {formatShortDuration(durationMillis)}
    </span>
  );
}

function GroupHeader({
  rows,
  expanded,
  onClick,
}: {
  rows: AssistantToolCallPart[];
  expanded: boolean;
  onClick: () => void;
}) {
  const runningCount = rows.filter((row) => row.status === 'running').length;
  const doneCount = rows.length - runningCount;
  const failedCount = rows.filter((row) => row.status === 'failed').length;
  const isRunning = runningCount > 0;
  const durationMillis = isRunning ? null : groupDurationMillis(rows);

  return (
    <button type="button" aria-expanded={expanded} onClick={onClick} className={headerButtonClass}>
      <ChevronDown
        aria-hidden="true"
        size={ICON_SIZE.sm}
        className={expanded ? 'shrink-0' : 'shrink-0 -rotate-90'}
      />
      <span className="font-mono text-label-sm uppercase tracking-wider">
        {formatCount(rows.length, 'tool call')}
        {isRunning && ` · ${doneCount} of ${rows.length} done`}
        {failedCount > 0 && (
          <>
            {' · '}
            <span className="text-error dark:text-dark-error">{failedCount} failed</span>
          </>
        )}
      </span>
      <span className="flex-1" />
      <GroupHeaderMeta isRunning={isRunning} durationMillis={durationMillis} />
    </button>
  );
}

export function AssistantToolGroup({
  messageId,
  groupKey,
  rows,
  messageStreaming,
  disclosureOverrides,
  onToggle,
}: {
  messageId: string;
  groupKey: string;
  rows: AssistantToolCallPart[];
  messageStreaming: boolean;
  disclosureOverrides: DisclosureOverrides;
  onToggle: (key: string, currentExpanded: boolean) => void;
}) {
  const defaultExpanded = messageStreaming || rows.length <= AUTO_COLLAPSE_THRESHOLD;
  const expanded = disclosureOverrides[groupKey] ?? defaultExpanded;

  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <GroupHeader rows={rows} expanded={expanded} onClick={() => onToggle(groupKey, expanded)} />
      {expanded && (
        <div className="flex min-w-0 flex-col gap-0.5 pl-4.5">
          {rows.map((row) => {
            const rowKey = `${messageId}:call:${row.callId}`;
            return (
              <AssistantToolRow
                key={row.callId}
                part={row}
                disclosureKey={rowKey}
                expandedOverride={disclosureOverrides[rowKey]}
                onToggle={onToggle}
              />
            );
          })}
        </div>
      )}
    </div>
  );
}
