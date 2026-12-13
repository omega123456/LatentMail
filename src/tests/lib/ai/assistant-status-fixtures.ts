import type { AssistantMessage } from '@/stores/assistant';
import type {
  AssistantCompactionPart,
  AssistantTextPart,
  AssistantThinkingPart,
  AssistantToolCallPart,
} from '@/stores/assistant/parts';

const TOOL_DURATION_MILLIS = 100;
const MESSAGES_BEFORE_COMPACTION = 10;

export function assistantMessage(overrides: Partial<AssistantMessage> = {}): AssistantMessage {
  return {
    id: 'assistant-1',
    role: 'assistant',
    text: '',
    parts: [],
    outcome: 'streaming',
    errorKind: null,
    errorMessage: null,
    sources: [],
    finalRound: null,
    modelWait: null,
    streaming: true,
    createdAt: 0,
    ...overrides,
  };
}

export function toolCallPart(
  overrides: Partial<AssistantToolCallPart> = {},
): AssistantToolCallPart {
  const status = overrides.status ?? 'running';
  const finished = status !== 'running';
  return {
    kind: 'toolCall',
    callId: 'call-1',
    round: 1,
    callsInRound: 1,
    tool: 'search_messages',
    target: 'q',
    input: {},
    status: status,
    count: finished ? 1 : null,
    preview: [],
    moreCount: 0,
    error: null,
    durationMillis: finished ? TOOL_DURATION_MILLIS : null,
    catalogue: null,
    firstRun: false,
    ...overrides,
  };
}

export function thinkingPart(
  overrides: Partial<AssistantThinkingPart> = {},
): AssistantThinkingPart {
  return {
    kind: 'thinking',
    partId: 'thinking-1',
    round: 1,
    text: 'streamed thought',
    finished: false,
    durationMillis: null,
    returned: true,
    ...overrides,
  };
}

export function textPart(overrides: Partial<AssistantTextPart> = {}): AssistantTextPart {
  return {
    kind: 'text',
    partId: 'text-1',
    round: 1,
    text: 'streamed token',
    ...overrides,
  };
}

export function compactionPart(
  overrides: Partial<AssistantCompactionPart> = {},
): AssistantCompactionPart {
  return {
    kind: 'compaction',
    partId: 'compaction-1',
    scope: 'currentQuestion',
    round: 1,
    status: 'summarised',
    startedAtMillis: 0,
    messagesBefore: MESSAGES_BEFORE_COMPACTION,
    messagesAfter: 1,
    summary: 'sum',
    foldsEarlierSummary: false,
    ...overrides,
  };
}
