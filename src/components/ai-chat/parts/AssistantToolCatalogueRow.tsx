import { Wrench } from 'lucide-react';
import { ICON_SIZE } from '@/components/shared/icon-size';
import { catalogueRowCopy, toolHumanName } from '@/lib/ai/tool-presentation';
import { formatShortDuration } from '@/lib/format/duration';
import type { AssistantToolCallPart } from '@/stores/assistant/parts';
import { ToolStatusGlyph } from './AssistantToolRow';

const rowButtonClass =
  'flex w-full min-w-0 cursor-pointer items-center gap-1.75 rounded-chip px-1 py-0.75 text-left hover:bg-surface-container-low focus-visible:outline-2 focus-visible:outline-primary dark:hover:bg-dark-surface-container-low';

const errorBoxClass =
  'ml-6 mt-0.5 mb-1 flex flex-col gap-0.5 rounded-chip bg-surface-container-low px-2.5 py-2 text-snippet whitespace-pre-wrap break-words text-on-surface-variant dark:bg-dark-surface-container-low dark:text-dark-on-surface-variant';

function CatalogueExpansion({ part }: { part: AssistantToolCallPart }) {
  if (part.status === 'failed' && part.error !== null) {
    return <div className={errorBoxClass}>{part.error}</div>;
  }
  if (part.catalogue === null || part.catalogue.toolNames.length === 0) return null;
  const added = new Set(part.catalogue.added);
  return (
    <div className="ml-6 mt-0.5 mb-1 flex flex-col gap-0.5 text-snippet text-on-surface-variant dark:text-dark-on-surface-variant">
      {part.catalogue.toolNames.map((name) => (
        <span key={name}>
          {toolHumanName(name)}
          {added.has(name) && (
            <span className="ml-1.5 font-mono text-label-sm uppercase tracking-wider text-primary dark:text-dark-primary">
              new
            </span>
          )}
        </span>
      ))}
    </div>
  );
}

function CatalogueRowTail({
  part,
  countLabel,
}: {
  part: AssistantToolCallPart;
  countLabel: string | null;
}) {
  const showDuration =
    part.durationMillis !== null && (part.status === 'done' || part.status === 'failed');
  return (
    <>
      {countLabel !== null && (
        <span className="shrink-0 font-mono text-label-sm tabular-nums text-on-surface-variant dark:text-dark-on-surface-variant">
          {countLabel}
        </span>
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

export function AssistantToolCatalogueRow({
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
  const failed = part.status === 'failed';
  const expanded = expandedOverride ?? failed;
  const copy = catalogueRowCopy({
    status: part.status,
    firstRun: part.firstRun,
    count: part.count,
    catalogue: part.catalogue,
  });
  const verbToneClass = failed
    ? 'text-error dark:text-dark-error'
    : 'text-on-surface dark:text-dark-on-surface';

  return (
    <div className="min-w-0">
      <button
        type="button"
        aria-expanded={expanded}
        onClick={() => onToggle(disclosureKey, expanded)}
        className={rowButtonClass}
      >
        <Wrench
          aria-hidden="true"
          size={ICON_SIZE.sm}
          className="shrink-0 text-on-surface-variant dark:text-dark-on-surface-variant"
        />
        <span className={`shrink-0 text-snippet font-medium ${verbToneClass}`}>{copy.verb}</span>
        {copy.argument !== null ? (
          <span className="hidden min-w-0 flex-1 truncate text-snippet text-on-surface-variant @xs:block dark:text-dark-on-surface-variant">
            {copy.argument}
          </span>
        ) : (
          <span className="min-w-0 flex-1" />
        )}
        <CatalogueRowTail part={part} countLabel={copy.countLabel} />
      </button>
      {expanded && <CatalogueExpansion part={part} />}
    </div>
  );
}
