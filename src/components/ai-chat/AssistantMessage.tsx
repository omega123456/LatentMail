import { CopyButton } from '@/components/shared/CopyButton';
import { MODEL_WAIT_LABELS } from '@/lib/ai/assistant-status';
import { AI_ERROR_COPY } from '@/lib/ai/tool-presentation';
import type { AiChatSource } from '@/lib/types/ipc';
import type { AssistantMessage as AssistantMessageModel } from '@/stores/assistant';
import {
  hasFailedCompaction,
  type AssistantCompactionPart,
  type AssistantMessagePart,
  type AssistantTextPart,
  type AssistantThinkingPart,
  type AssistantToolCallPart,
  type DisclosureOverrides,
} from '@/stores/assistant/parts';
import { AssistantMarkdown } from './AssistantMarkdown';
import { AssistantSources } from './AssistantSources';
import { AssistantStatusAnnouncer } from './AssistantStatusAnnouncer';
import { AssistantCompactionMarker } from './parts/AssistantCompactionMarker';
import { AssistantTerminalLine } from './parts/AssistantTerminalLine';
import { AssistantThinking } from './parts/AssistantThinking';
import { AssistantToolCatalogueRow } from './parts/AssistantToolCatalogueRow';
import { AssistantToolGroup } from './parts/AssistantToolGroup';

const roleClass =
  'font-mono text-label-sm uppercase text-on-surface-variant dark:text-dark-on-surface-variant';

const bubbleClass =
  'max-w-11/12 self-end rounded-md rounded-br-sm bg-surface-container-high px-2.5 py-2 text-body-sm whitespace-pre-wrap dark:bg-dark-surface-container-high';

const EMPTY_REFERENCES: ReadonlySet<number> = new Set();
const EMPTY_OVERRIDES: DisclosureOverrides = {};
const NOOP_TOGGLE = () => undefined;

type RenderBlock =
  | { kind: 'catalogue'; key: string; part: AssistantToolCallPart }
  | { kind: 'thinking'; key: string; part: AssistantThinkingPart; hasNextPart: boolean }
  | { kind: 'toolGroup'; key: string; round: number; rows: AssistantToolCallPart[] }
  | { kind: 'interimText'; key: string; part: AssistantTextPart }
  | { kind: 'compaction'; key: string; part: AssistantCompactionPart };

type BlockViewContext = {
  messageId: string;
  streaming: boolean;
  disclosureOverrides: DisclosureOverrides;
  onToggleDisclosure: (key: string, currentExpanded: boolean) => void;
};

function appendPartToBlocks(
  blocks: RenderBlock[],
  part: AssistantMessagePart,
  hasNextPart: boolean,
) {
  if (part.kind === 'toolCall' && part.round === 0 && part.tool === 'list_tools') {
    blocks.push({ kind: 'catalogue', key: part.callId, part: part });
    return;
  }
  if (part.kind === 'toolCall') {
    const previous = blocks[blocks.length - 1];
    if (previous?.kind === 'toolGroup' && previous.round === part.round) {
      previous.rows.push(part);
      return;
    }
    blocks.push({
      kind: 'toolGroup',
      key: `round-${part.round}-${part.callId}`,
      round: part.round,
      rows: [part],
    });
    return;
  }
  if (part.kind === 'thinking') {
    blocks.push({ kind: 'thinking', key: part.partId, part: part, hasNextPart: hasNextPart });
    return;
  }
  if (part.kind === 'compaction') {
    blocks.push({ kind: 'compaction', key: part.partId, part: part });
    return;
  }
  blocks.push({ kind: 'interimText', key: part.partId, part: part });
}

function partitionParts(
  parts: AssistantMessagePart[],
  omitEarlierCompaction: boolean,
): { blocks: RenderBlock[]; finalAnswerText: string } {
  const visible = omitEarlierCompaction
    ? parts.filter((part) => !(part.kind === 'compaction' && part.scope === 'earlierQuestions'))
    : parts;
  const lastPart = visible[visible.length - 1];
  const hasFinalPart = lastPart?.kind === 'text';
  const bodyEnd = hasFinalPart ? visible.length - 1 : visible.length;
  const blocks: RenderBlock[] = [];
  for (let index = 0; index < bodyEnd; index += 1) {
    appendPartToBlocks(blocks, visible[index], index < visible.length - 1);
  }
  return { blocks: blocks, finalAnswerText: hasFinalPart ? lastPart.text : '' };
}

function resolveAnswerText(finalAnswerText: string, message: AssistantMessageModel): string {
  if (finalAnswerText.length > 0) return finalAnswerText;
  if (message.parts.length === 0) return message.text;
  return '';
}

function copyTextForMessage(message: AssistantMessageModel, answerText: string): string {
  if (message.role === 'user') return message.text;
  if (answerText.length > 0) return answerText;
  if (message.text.length > 0) return message.text;
  if (message.errorKind !== null) return AI_ERROR_COPY[message.errorKind];
  if (message.errorMessage !== null) return message.errorMessage;
  return '';
}

function renderBlock(block: RenderBlock, context: BlockViewContext) {
  const { messageId, streaming, disclosureOverrides, onToggleDisclosure } = context;
  if (block.kind === 'catalogue') {
    const key = `${messageId}:call:${block.part.callId}`;
    return (
      <AssistantToolCatalogueRow
        part={block.part}
        disclosureKey={key}
        expandedOverride={disclosureOverrides[key]}
        onToggle={onToggleDisclosure}
      />
    );
  }
  if (block.kind === 'thinking') {
    const key = `${messageId}:thinking:${block.part.partId}`;
    return (
      <AssistantThinking
        part={block.part}
        disclosureKey={key}
        hasNextPart={block.hasNextPart}
        messageStreaming={streaming}
        expandedOverride={disclosureOverrides[key]}
        onToggle={onToggleDisclosure}
      />
    );
  }
  if (block.kind === 'toolGroup') {
    return (
      <AssistantToolGroup
        messageId={messageId}
        groupKey={`${messageId}:round:${block.round}`}
        rows={block.rows}
        messageStreaming={streaming}
        disclosureOverrides={disclosureOverrides}
        onToggle={onToggleDisclosure}
      />
    );
  }
  if (block.kind === 'compaction') {
    const key = `${messageId}:compaction:${block.part.partId}`;
    return (
      <AssistantCompactionMarker
        part={block.part}
        disclosureKey={key}
        expandedOverride={disclosureOverrides[key]}
        onToggle={onToggleDisclosure}
      />
    );
  }
  const interimTone = streaming
    ? 'text-on-surface dark:text-dark-on-surface'
    : 'text-on-surface-variant dark:text-dark-on-surface-variant';
  return <p className={`text-body-sm whitespace-pre-wrap ${interimTone}`}>{block.part.text}</p>;
}

function StreamingIndicator({ modelWait }: Pick<AssistantMessageModel, 'modelWait'>) {
  if (modelWait) {
    return (
      <span
        aria-hidden="true"
        className="text-label-md text-on-surface-variant dark:text-dark-on-surface-variant"
      >
        {MODEL_WAIT_LABELS[modelWait.phase]}
      </span>
    );
  }
  return (
    <span
      data-testid="assistant-caret"
      aria-hidden="true"
      className="inline-block h-3.5 w-1.5 rounded-glyph bg-primary dark:bg-dark-primary"
    />
  );
}

function AssistantMessageContent({
  message,
  blocks,
  answerText,
  knownReferences,
  blockContext,
  onSourceActivate,
  onRetry,
}: {
  message: AssistantMessageModel;
  blocks: RenderBlock[];
  answerText: string;
  knownReferences: ReadonlySet<number>;
  blockContext: BlockViewContext;
  onSourceActivate: (source: AiChatSource) => void;
  onRetry?: () => void;
}) {
  const suppressFailureAlert =
    message.outcome === 'failed' &&
    message.errorKind === 'contextExceeded' &&
    hasFailedCompaction(message.parts);

  return (
    <>
      <AssistantStatusAnnouncer message={message} />
      {blocks.map((block) => (
        <div key={block.key} className="min-w-0">
          {renderBlock(block, blockContext)}
        </div>
      ))}
      {answerText.length > 0 && (
        <AssistantMarkdown text={answerText} knownReferences={knownReferences} />
      )}
      {message.streaming && <StreamingIndicator modelWait={message.modelWait} />}
      <AssistantTerminalLine
        outcome={message.outcome}
        errorKind={message.errorKind}
        errorMessage={message.errorMessage}
        suppressFailureAlert={suppressFailureAlert}
        onRetry={onRetry}
      />
      <AssistantSources sources={message.sources} onActivate={onSourceActivate} />
    </>
  );
}

export function AssistantMessage({
  message,
  knownReferences = EMPTY_REFERENCES,
  disclosureOverrides = EMPTY_OVERRIDES,
  omitEarlierCompaction = false,
  onToggleDisclosure = NOOP_TOGGLE,
  onSourceActivate,
  onRetry,
}: {
  message: AssistantMessageModel;
  knownReferences?: ReadonlySet<number>;
  disclosureOverrides?: DisclosureOverrides;
  omitEarlierCompaction?: boolean;
  onToggleDisclosure?: (key: string, currentExpanded: boolean) => void;
  onSourceActivate: (source: AiChatSource) => void;
  onRetry?: () => void;
}) {
  const { blocks, finalAnswerText } = partitionParts(message.parts, omitEarlierCompaction);
  const answerText = resolveAnswerText(finalAnswerText, message);
  const copyValue = copyTextForMessage(message, answerText);

  return (
    <div
      data-testid={`assistant-message-${message.role}`}
      aria-busy={message.streaming ? 'true' : undefined}
      className="group flex min-w-0 flex-col gap-1.5"
    >
      <span className="flex items-center gap-1.5">
        <span className={roleClass}>{message.role === 'user' ? 'You' : 'Assistant'}</span>
        {copyValue.length > 0 && (
          <span className="ml-auto flex">
            <CopyButton value={copyValue} label="Copy message" confirmation="Copied message" />
          </span>
        )}
      </span>
      {message.role === 'user' ? (
        <span className={bubbleClass}>{message.text}</span>
      ) : (
        <AssistantMessageContent
          message={message}
          blocks={blocks}
          answerText={answerText}
          knownReferences={knownReferences}
          blockContext={{
            messageId: message.id,
            streaming: message.streaming,
            disclosureOverrides: disclosureOverrides,
            onToggleDisclosure: onToggleDisclosure,
          }}
          onSourceActivate={onSourceActivate}
          onRetry={onRetry}
        />
      )}
    </div>
  );
}
