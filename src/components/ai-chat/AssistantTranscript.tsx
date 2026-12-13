import { Fragment, useEffect, useMemo, useRef } from 'react';
import type { AiChatSource } from '@/lib/types/ipc';
import {
  useAssistantStore,
  type AssistantMessage as AssistantMessageModel,
} from '@/stores/assistant';
import type { AssistantCompactionPart, DisclosureOverrides } from '@/stores/assistant/parts';
import { AssistantJumpToLatest } from './AssistantJumpToLatest';
import { AssistantMessage } from './AssistantMessage';
import { AssistantCompactionMarker } from './parts/AssistantCompactionMarker';

const FOLLOW_BOTTOM_THRESHOLD_PX = 60;

function earlierCompactionsFor(
  messages: AssistantMessageModel[],
  userIndex: number,
): { messageId: string; parts: AssistantCompactionPart[] } | null {
  const next = messages[userIndex + 1];
  if (next?.role !== 'assistant') return null;
  const parts = next.parts.filter(
    (part): part is AssistantCompactionPart =>
      part.kind === 'compaction' && part.scope === 'earlierQuestions',
  );
  if (parts.length === 0) return null;
  return { messageId: next.id, parts: parts };
}

function questionForAssistant(
  messages: AssistantMessageModel[],
  assistantIndex: number,
): string | null {
  const previous = messages[assistantIndex - 1];
  if (previous?.role !== 'user') return null;
  return previous.text;
}

function followSignature(messages: AssistantMessageModel[]): string {
  const last = messages.at(-1);
  if (!last) return '0';
  const lastPart = last.parts.at(-1);
  const partTextLength =
    lastPart && (lastPart.kind === 'text' || lastPart.kind === 'thinking')
      ? lastPart.text.length
      : 0;
  return `${messages.length}:${last.parts.length}:${partTextLength}:${last.text.length}:${last.sources.length}:${last.outcome}:${last.modelWait?.phase}`;
}

function EarlierCompactionMarkers({
  group,
  disclosureOverrides,
  onToggleDisclosure,
}: {
  group: { messageId: string; parts: AssistantCompactionPart[] } | null;
  disclosureOverrides: DisclosureOverrides;
  onToggleDisclosure: (key: string, currentExpanded: boolean) => void;
}) {
  if (group === null) return null;
  return (
    <>
      {group.parts.map((part) => {
        const key = `${group.messageId}:compaction:${part.partId}`;
        return (
          <AssistantCompactionMarker
            key={part.partId}
            part={part}
            disclosureKey={key}
            expandedOverride={disclosureOverrides[key]}
            onToggle={onToggleDisclosure}
          />
        );
      })}
    </>
  );
}

function useTranscriptAutoFollow(messages: AssistantMessageModel[]) {
  const region = useRef<HTMLDivElement>(null);
  const followBottom = useAssistantStore((assistant) => assistant.followBottom);
  const setFollowBottom = useAssistantStore((assistant) => assistant.setFollowBottom);
  const follow = followSignature(messages);

  useEffect(() => {
    const element = region.current;
    if (element && followBottom) {
      element.scrollTop = element.scrollHeight;
    }
  }, [follow, followBottom]);

  const handleScroll = () => {
    const element = region.current;
    if (!element) return;
    const distance = element.scrollHeight - element.scrollTop - element.clientHeight;
    const nearBottom = distance <= FOLLOW_BOTTOM_THRESHOLD_PX;
    if (nearBottom !== followBottom) {
      setFollowBottom(nearBottom);
    }
  };

  const jumpToLatest = () => {
    const element = region.current;
    if (element) element.scrollTop = element.scrollHeight;
    setFollowBottom(true);
  };

  return { region, followBottom, handleScroll, jumpToLatest };
}

export function AssistantTranscript({
  messages,
  onSourceActivate,
  onRetry,
}: {
  messages: AssistantMessageModel[];
  onSourceActivate: (source: AiChatSource) => void;
  onRetry?: (question: string) => void;
}) {
  const knownReferencesList = useAssistantStore((assistant) => assistant.knownReferences);
  const disclosureOverrides = useAssistantStore((assistant) => assistant.disclosureOverrides);
  const toggleDisclosure = useAssistantStore((assistant) => assistant.toggleDisclosure);
  const knownReferences = useMemo(() => new Set(knownReferencesList), [knownReferencesList]);
  const { region, followBottom, handleScroll, jumpToLatest } = useTranscriptAutoFollow(messages);

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div
        ref={region}
        role="log"
        aria-live="off"
        aria-label="Assistant conversation"
        onScroll={handleScroll}
        className="flex min-h-0 min-w-0 flex-1 flex-col gap-4.5 overflow-y-auto overflow-x-hidden p-3.5"
      >
        {messages.map((message, index) => {
          const earlierCompactions =
            message.role === 'user' ? earlierCompactionsFor(messages, index) : null;
          const retryQuestion =
            message.role === 'assistant' ? questionForAssistant(messages, index) : null;
          return (
            <Fragment key={message.id}>
              <EarlierCompactionMarkers
                group={earlierCompactions}
                disclosureOverrides={disclosureOverrides}
                onToggleDisclosure={toggleDisclosure}
              />
              <AssistantMessage
                message={message}
                knownReferences={knownReferences}
                disclosureOverrides={disclosureOverrides}
                omitEarlierCompaction
                onToggleDisclosure={toggleDisclosure}
                onSourceActivate={onSourceActivate}
                onRetry={
                  retryQuestion !== null && onRetry ? () => onRetry(retryQuestion) : undefined
                }
              />
            </Fragment>
          );
        })}
      </div>
      {!followBottom && <AssistantJumpToLatest onClick={jumpToLatest} />}
    </div>
  );
}
