import { formatCount } from '@/lib/format/strings';
import type { AiChatModelWait } from '@/lib/types/ipc';
import type { AssistantMessage } from '@/stores/assistant';
import type {
  AssistantCompactionPart,
  AssistantMessagePart,
  AssistantOutcome,
  AssistantToolCallPart,
} from '@/stores/assistant/parts';

export type AssistantStatusKind =
  | 'silent'
  | 'answering'
  | 'modelWaiting'
  | 'runningTools'
  | 'summarised'
  | 'answerReady'
  | 'stopped';

export type AssistantStatusPhase = {
  kind: AssistantStatusKind;
  key: string;
  announcement: string;
};

type ToolRound = {
  startedCount: number;
  callsInRound: number;
};

type ToolRounds = Map<number, ToolRound>;

type PhaseStep<Part extends AssistantMessagePart> = (
  current: AssistantStatusPhase,
  part: Part,
  toolRounds: ToolRounds,
) => AssistantStatusPhase;

type PhaseStepsByKind = {
  [Kind in AssistantMessagePart['kind']]: PhaseStep<Extract<AssistantMessagePart, { kind: Kind }>>;
};

const FIRST_MODEL_ROUND = 1;
const ANSWERING_ANNOUNCEMENT = 'Answering';
const SUMMARISED_ANNOUNCEMENT = 'Earlier messages summarised';
const ANSWER_READY_ANNOUNCEMENT = 'Answer ready';
const STOPPED_ANNOUNCEMENT = 'Stopped';
const SUMMARISED_COMPACTION_STATUSES: ReadonlySet<AssistantCompactionPart['status']> = new Set([
  'summarised',
  'fallback',
]);

const SILENT_PHASE: AssistantStatusPhase = { kind: 'silent', key: 'silent', announcement: '' };
const STOPPED_PHASE: AssistantStatusPhase = {
  kind: 'stopped',
  key: 'stopped',
  announcement: STOPPED_ANNOUNCEMENT,
};
const OPENING_ANSWERING_PHASE: AssistantStatusPhase = {
  kind: 'answering',
  key: 'answering',
  announcement: ANSWERING_ANNOUNCEMENT,
};

function answeringAfter(current: AssistantStatusPhase): AssistantStatusPhase {
  if (current.kind === 'answering') return current;
  return {
    kind: 'answering',
    key: `answering-after-${current.key}`,
    announcement: ANSWERING_ANNOUNCEMENT,
  };
}

function isAnnouncedToolCall(part: AssistantToolCallPart): boolean {
  return part.round >= FIRST_MODEL_ROUND;
}

function collectToolRounds(parts: AssistantMessagePart[]): ToolRounds {
  const toolRounds: ToolRounds = new Map();
  const toolCalls = parts.filter(
    (part): part is AssistantToolCallPart => part.kind === 'toolCall' && isAnnouncedToolCall(part),
  );
  for (const toolCall of toolCalls) {
    const startedBefore = toolRounds.get(toolCall.round)?.startedCount ?? 0;
    toolRounds.set(toolCall.round, {
      startedCount: startedBefore + 1,
      callsInRound: toolCall.callsInRound,
    });
  }
  return toolRounds;
}

function haveAllStartsArrived(toolRound: ToolRound): boolean {
  return toolRound.startedCount >= toolRound.callsInRound;
}

function runningToolsPhase(round: number, toolRound: ToolRound): AssistantStatusPhase {
  return {
    kind: 'runningTools',
    key: `tools-round-${round}`,
    announcement: `Running ${formatCount(toolRound.startedCount, 'tool')}`,
  };
}

const stepToolCall: PhaseStep<AssistantToolCallPart> = (current, part, toolRounds) => {
  const toolRound = toolRounds.get(part.round);
  if (toolRound === undefined) return current;
  if (!haveAllStartsArrived(toolRound)) return current;
  return runningToolsPhase(part.round, toolRound);
};

const stepCompaction: PhaseStep<AssistantCompactionPart> = (current, part) => {
  if (!SUMMARISED_COMPACTION_STATUSES.has(part.status)) return current;
  return {
    kind: 'summarised',
    key: `compaction-${part.partId}`,
    announcement: SUMMARISED_ANNOUNCEMENT,
  };
};

const PHASE_STEPS: PhaseStepsByKind = {
  thinking: (current) => answeringAfter(current),
  text: (current) => answeringAfter(current),
  toolCall: stepToolCall,
  compaction: stepCompaction,
};

function stepPhase(
  current: AssistantStatusPhase,
  part: AssistantMessagePart,
  toolRounds: ToolRounds,
): AssistantStatusPhase {
  const step = PHASE_STEPS[part.kind] as PhaseStep<AssistantMessagePart>;
  return step(current, part, toolRounds);
}

export const MODEL_WAIT_LABELS: Record<AiChatModelWait['phase'], string> = {
  model: 'Waiting for the model…',
  finalAnswer: 'Preparing the final answer…',
};

function streamingPhase({ parts, modelWait }: AssistantMessage): AssistantStatusPhase {
  if (modelWait) {
    return {
      kind: 'modelWaiting',
      key: `wait-${modelWait.requestId}-${modelWait.round}-${modelWait.phase}`,
      announcement: MODEL_WAIT_LABELS[modelWait.phase],
    };
  }
  const toolRounds = collectToolRounds(parts);
  return parts.reduce(
    (current, part) => stepPhase(current, part, toolRounds),
    OPENING_ANSWERING_PHASE,
  );
}

function answerReadyAnnouncement(message: AssistantMessage): string {
  if (message.sources.length === 0) return ANSWER_READY_ANNOUNCEMENT;
  return `${ANSWER_READY_ANNOUNCEMENT}, ${formatCount(message.sources.length, 'source')}`;
}

function answerReadyPhase(message: AssistantMessage): AssistantStatusPhase {
  return {
    kind: 'answerReady',
    key: 'answer-ready',
    announcement: answerReadyAnnouncement(message),
  };
}

const PHASE_BY_OUTCOME: Record<
  AssistantOutcome,
  (message: AssistantMessage) => AssistantStatusPhase
> = {
  streaming: streamingPhase,
  searchStalled: answerReadyPhase,
  complete: answerReadyPhase,
  roundLimit: answerReadyPhase,
  stopped: () => STOPPED_PHASE,
  failed: () => SILENT_PHASE,
};

export function assistantStatusPhase(message: AssistantMessage): AssistantStatusPhase {
  if (message.role !== 'assistant') return SILENT_PHASE;
  return PHASE_BY_OUTCOME[message.outcome](message);
}
