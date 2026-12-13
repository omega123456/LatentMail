import { useEffect, useRef, useState } from 'react';
import { Brain, ChevronDown } from 'lucide-react';
import { ICON_SIZE } from '@/components/shared/icon-size';
import { formatShortDuration } from '@/lib/format/duration';
import type { AssistantThinkingPart } from '@/stores/assistant/parts';

const TAIL_THRESHOLD_PX = 24;

const containerClass =
  'flex flex-col rounded-control bg-surface-container dark:bg-dark-surface-container';

const headerClass =
  'flex w-full items-center gap-1.75 rounded-control px-2.25 py-1.5 text-left text-label-md font-semibold tracking-normal text-on-surface-variant dark:text-dark-on-surface-variant';

const bodyClass =
  'max-h-40 overflow-y-auto px-2.5 pb-2.25 pl-7.5 text-snippet whitespace-pre-wrap text-on-surface-variant focus-visible:outline-2 focus-visible:outline-primary dark:text-dark-on-surface-variant';

function NoThinkingReturned({ durationMillis }: { durationMillis: number | null }) {
  return (
    <div className={containerClass}>
      <div className={headerClass}>
        <Brain aria-hidden="true" size={ICON_SIZE.sm} className="shrink-0" />
        <span>Thought for {formatShortDuration(durationMillis ?? 0)}</span>
      </div>
      <p className="px-2.5 pb-2.25 pl-7.5 text-snippet text-on-surface-variant dark:text-dark-on-surface-variant">
        The model did not return its thinking.
      </p>
    </div>
  );
}

function ThinkingBody({
  text,
  onFocusChange,
}: {
  text: string;
  onFocusChange: (focused: boolean) => void;
}) {
  const bodyRef = useRef<HTMLDivElement>(null);
  const followTailRef = useRef(true);

  useEffect(() => {
    const body = bodyRef.current;
    if (body === null || !followTailRef.current) return;
    body.scrollTop = body.scrollHeight;
  }, [text]);

  const handleScroll = () => {
    const body = bodyRef.current;
    if (body === null) return;
    const distanceFromBottom = body.scrollHeight - body.scrollTop - body.clientHeight;
    followTailRef.current = distanceFromBottom <= TAIL_THRESHOLD_PX;
  };

  return (
    <div
      ref={bodyRef}
      role="textbox"
      aria-readonly="true"
      aria-multiline="true"
      aria-label="Thinking"
      tabIndex={0}
      onFocus={() => onFocusChange(true)}
      onBlur={() => onFocusChange(false)}
      onScroll={handleScroll}
      className={bodyClass}
    >
      {text}
    </div>
  );
}

function thinkingLabel(part: AssistantThinkingPart): string {
  if (!part.finished) return 'Thinking…';
  return `Thought for ${formatShortDuration(part.durationMillis ?? 0)}`;
}

export function AssistantThinking({
  part,
  disclosureKey,
  hasNextPart,
  messageStreaming,
  expandedOverride,
  onToggle,
}: {
  part: AssistantThinkingPart;
  disclosureKey: string;
  hasNextPart: boolean;
  messageStreaming: boolean;
  expandedOverride: boolean | undefined;
  onToggle: (key: string, currentExpanded: boolean) => void;
}) {
  const [bodyFocused, setBodyFocused] = useState(false);

  if (part.finished && !part.returned) {
    return <NoThinkingReturned durationMillis={part.durationMillis} />;
  }

  const defaultExpanded = !part.finished || (!hasNextPart && messageStreaming) || bodyFocused;
  const expanded = expandedOverride ?? defaultExpanded;

  return (
    <div className={containerClass}>
      <button
        type="button"
        aria-expanded={expanded}
        onClick={() => onToggle(disclosureKey, expanded)}
        className={`${headerClass} cursor-pointer focus-visible:outline-2 focus-visible:outline-primary`}
      >
        <Brain aria-hidden="true" size={ICON_SIZE.sm} className="shrink-0" />
        <span>{thinkingLabel(part)}</span>
        <span className="flex-1" />
        <ChevronDown
          aria-hidden="true"
          size={ICON_SIZE.sm}
          className={expanded ? 'shrink-0' : 'shrink-0 -rotate-90'}
        />
      </button>
      {expanded && part.text.length > 0 && (
        <ThinkingBody text={part.text} onFocusChange={setBodyFocused} />
      )}
    </div>
  );
}
