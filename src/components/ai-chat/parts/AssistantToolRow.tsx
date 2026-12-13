import { Check, LoaderCircle, Minus, TriangleAlert } from 'lucide-react';
import { ICON_SIZE } from '@/components/shared/icon-size';
import {
  formatToolCount,
  TOOL_TEXT_SEPARATOR,
  toolInputQualifier,
  toolPresentation,
  toolStatusLabel,
  type ToolStatusKind,
  type ToolTargetStyle,
} from '@/lib/ai/tool-presentation';
import { formatShortDuration } from '@/lib/format/duration';
import type { AssistantToolCallPart } from '@/stores/assistant/parts';

const rowButtonClass =
  'flex w-full min-w-0 cursor-pointer items-center gap-1.75 rounded-chip px-1 py-0.75 text-left hover:bg-surface-container-low focus-visible:outline-2 focus-visible:outline-primary dark:hover:bg-dark-surface-container-low';

const detailBoxClass =
  'ml-6 mt-0.5 mb-1 flex flex-col gap-0.5 rounded-chip bg-surface-container-low px-2.5 py-2 text-snippet whitespace-pre-wrap break-words text-on-surface-variant dark:bg-dark-surface-container-low dark:text-dark-on-surface-variant';

const detailLabelClass = 'font-mono text-label-sm uppercase tracking-wider';

const rowMetaLabelClass =
  'shrink-0 font-mono text-label-sm tabular-nums text-on-surface-variant dark:text-dark-on-surface-variant';

export function ToolStatusGlyph({ status }: { status: ToolStatusKind }) {
  if (status === 'running') {
    return (
      <LoaderCircle
        aria-hidden="true"
        size={ICON_SIZE.sm}
        className="shrink-0 text-primary motion-safe:animate-spin dark:text-dark-primary"
      />
    );
  }
  if (status === 'done') {
    return (
      <Check
        aria-hidden="true"
        size={ICON_SIZE.sm}
        className="shrink-0 text-success dark:text-dark-success"
      />
    );
  }
  if (status === 'failed') {
    return (
      <TriangleAlert
        aria-hidden="true"
        size={ICON_SIZE.sm}
        className="shrink-0 text-error dark:text-dark-error"
      />
    );
  }
  return (
    <Minus
      aria-hidden="true"
      size={ICON_SIZE.sm}
      className="shrink-0 text-outline dark:text-dark-outline"
    />
  );
}

function ToolTargetText({ target, style }: { target: string; style: ToolTargetStyle }) {
  if (style === 'code') {
    return <code className="font-mono text-xs">{target}</code>;
  }
  if (style === 'semanticFilter') {
    const splitIndex = target.indexOf(TOOL_TEXT_SEPARATOR);
    if (splitIndex !== -1) {
      const query = target.slice(0, splitIndex);
      const filter = target.slice(splitIndex + TOOL_TEXT_SEPARATOR.length);
      return (
        <>
          {query}
          {TOOL_TEXT_SEPARATOR}
          <code className="font-mono text-xs">{filter}</code>
        </>
      );
    }
  }
  return <>{target}</>;
}

const CODE_INPUT_KEYS: ReadonlySet<string> = new Set(['query', 'filter']);

function formatInputValue(value: unknown): string {
  if (typeof value === 'string') return value;
  if (typeof value === 'number' || typeof value === 'boolean') return String(value);
  return JSON.stringify(value);
}

function ToolRowDetail({ part }: { part: AssistantToolCallPart }) {
  if (part.status === 'failed' && part.error !== null) {
    return <div className={detailBoxClass}>{part.error}</div>;
  }
  const inputEntries = Object.entries(part.input).filter(
    ([, value]) => value !== null && value !== undefined && value !== '',
  );
  if (inputEntries.length === 0 && part.preview.length === 0) return null;
  return (
    <div className={detailBoxClass}>
      {inputEntries.map(([key, value]) => {
        const formatted = formatInputValue(value);
        return (
          <div key={key} className="flex flex-col gap-0.5">
            <span className={detailLabelClass}>{key}</span>
            {CODE_INPUT_KEYS.has(key) ? (
              <code className="font-mono text-xs text-on-surface dark:text-dark-on-surface">
                {formatted}
              </code>
            ) : (
              <span>{formatted}</span>
            )}
          </div>
        );
      })}
      {part.preview.length > 0 && (
        <>
          <span className={detailLabelClass}>Results</span>
          {part.preview.map((line, index) => (
            <span key={`${index}-${line}`}>{line}</span>
          ))}
          {part.moreCount > 0 && (
            <span className="font-mono text-label-sm">+{part.moreCount} more</span>
          )}
        </>
      )}
    </div>
  );
}

function ToolRowTail({ part }: { part: AssistantToolCallPart }) {
  const countLabel = part.status === 'done' ? formatToolCount(part.tool, part.count) : null;
  const showDuration =
    part.durationMillis !== null && (part.status === 'done' || part.status === 'failed');
  return (
    <>
      {countLabel !== null && (
        <span className={rowMetaLabelClass}>{countLabel}</span>
      )}
      <ToolStatusGlyph status={part.status} />
      {showDuration && (
        <span className="hidden shrink-0 font-mono text-label-sm tabular-nums text-on-surface-variant @2xs:inline dark:text-dark-on-surface-variant">
          {formatShortDuration(part.durationMillis as number)}
        </span>
      )}
    </>
  );
}

export function AssistantToolRow({
  part,
  disclosureKey,
  expandedOverride,
  onToggle,
}: {
  part: AssistantToolCallPart;
  disclosureKey: string;
  expandedOverride: boolean | undefined;
  onToggle: (key: string, currentExpanded: boolean) => void;
}) {
  const presentation = toolPresentation(part.tool);
  const Icon = presentation.icon;
  const qualifier = toolInputQualifier(part.tool, part.input);
  const failed = part.status === 'failed';
  const expanded = expandedOverride ?? failed;
  const toneClass = failed
    ? 'text-error dark:text-dark-error'
    : 'text-on-surface dark:text-dark-on-surface';
  const targetToneClass = failed
    ? 'text-error dark:text-dark-error'
    : 'text-on-surface-variant dark:text-dark-on-surface-variant';

  return (
    <div className="min-w-0">
      <button
        type="button"
        aria-expanded={expanded}
        onClick={() => onToggle(disclosureKey, expanded)}
        className={rowButtonClass}
      >
        <Icon
          aria-hidden="true"
          size={ICON_SIZE.sm}
          className="shrink-0 text-on-surface-variant dark:text-dark-on-surface-variant"
        />
        <span className={`shrink-0 text-snippet font-medium ${toneClass}`}>
          {toolStatusLabel(part.tool, part.status)}
        </span>
        {part.target !== null ? (
          <span
            className={`hidden min-w-0 flex-1 truncate text-snippet @xs:block ${targetToneClass}`}
          >
            <ToolTargetText target={part.target} style={presentation.targetStyle} />
          </span>
        ) : (
          <span className="min-w-0 flex-1" />
        )}
        {qualifier !== null && <span className={rowMetaLabelClass}>{qualifier}</span>}
        <ToolRowTail part={part} />
      </button>
      {expanded && <ToolRowDetail part={part} />}
    </div>
  );
}
