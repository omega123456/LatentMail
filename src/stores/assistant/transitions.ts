import { getTime } from 'date-fns';
import type {
  AiChatContextUsage,
  AiChatErrorKind,
  AiChatEvent,
  AiChatOutcome,
  AiChatSource,
  ThinkingLevel,
} from '@/lib/types/ipc';
import type { AssistantMessage, AssistantRole } from '../assistant';
import {
  applyCompactionFinished,
  applyCompactionStarted,
  applyTextDelta,
  applyThinkingDelta,
  applyThinkingFinished,
  applyToolCallFinished,
  applyToolCallStarted,
  extractVisibleText,
  mergeKnownReferences,
  settlePartsOnOutcome,
  type AssistantMessagePart,
  type DisclosureOverrides,
} from './parts';

export type AssistantData = {
  sessionId: string;
  thinkingOverride: ThinkingLevel | undefined;
  contextUsage: AiChatContextUsage | null;
  accountId: string | null;
  messages: AssistantMessage[];
  activeRequestId: string | null;
  cancelPending: boolean;
  draft: string;
  historyCursor: number | null;
  displacedDraft: string | null;
  knownReferences: number[];
  disclosureOverrides: DisclosureOverrides;
  followBottom: boolean;
};

let sequence = 0;

function nextId(prefix: string): string {
  sequence += 1;
  return `${prefix}-${sequence}`;
}

export function createEmptyAssistantSession(accountId: string | null): AssistantData {
  return {
    sessionId: nextId('assistant-session'),
    thinkingOverride: undefined,
    contextUsage: null,
    accountId: accountId,
    messages: [],
    activeRequestId: null,
    cancelPending: false,
    draft: '',
    historyCursor: null,
    displacedDraft: null,
    knownReferences: [],
    disclosureOverrides: {},
    followBottom: true,
  };
}

function createMessage(role: AssistantRole, text: string, streaming: boolean): AssistantMessage {
  return {
    id: nextId(`assistant-${role}`),
    role: role,
    text: text,
    parts: [],
    outcome: streaming ? 'streaming' : 'complete',
    errorKind: null,
    errorMessage: null,
    sources: [],
    finalRound: null,
    modelWait: null,
    streaming: streaming,
    createdAt: getTime(new Date()),
  };
}

function withLastAssistant(
  messages: AssistantMessage[],
  update: (message: AssistantMessage) => AssistantMessage,
): AssistantMessage[] {
  const index = messages.map((entry) => entry.role).lastIndexOf('assistant');
  if (index === -1) return messages;
  return messages.map((entry, position) => (position === index ? update(entry) : entry));
}

function userQuestions(messages: AssistantMessage[]): string[] {
  return messages.filter((entry) => entry.role === 'user').map((entry) => entry.text);
}

function hasPriorCatalogueCall(messages: AssistantMessage[]): boolean {
  return messages.some(
    (entry) =>
      entry.role === 'assistant' &&
      entry.parts.some((part) => part.kind === 'toolCall' && part.tool === 'list_tools'),
  );
}

export function beginAssistantExchange(
  messages: AssistantMessage[],
  text: string,
): Partial<AssistantData> {
  return {
    messages: [
      ...messages,
      createMessage('user', text, false),
      createMessage('assistant', '', true),
    ],
    draft: '',
    historyCursor: null,
    displacedDraft: null,
    activeRequestId: null,
    cancelPending: false,
    followBottom: true,
  };
}

export function applyAssistantModelWait(
  messages: AssistantMessage[],
  event: Extract<AiChatEvent, { kind: 'modelWaiting' }>,
): AssistantMessage[] {
  return withLastAssistant(messages, (entry) => ({ ...entry, modelWait: event }));
}

function updateAssistantParts(
  messages: AssistantMessage[],
  updater: (parts: AssistantMessagePart[]) => AssistantMessagePart[],
): AssistantMessage[] {
  return withLastAssistant(messages, (entry) => {
    const parts = updater(entry.parts);
    return {
      ...entry,
      modelWait: null,
      parts: parts,
      text: extractVisibleText(parts) || entry.text,
    };
  });
}

export function applyAssistantThinkingDelta(
  messages: AssistantMessage[],
  event: Extract<AiChatEvent, { kind: 'thinkingDelta' }>,
): AssistantMessage[] {
  return updateAssistantParts(messages, (parts) => applyThinkingDelta(parts, event));
}

export function applyAssistantThinkingFinished(
  messages: AssistantMessage[],
  event: Extract<AiChatEvent, { kind: 'thinkingFinished' }>,
): AssistantMessage[] {
  return updateAssistantParts(messages, (parts) => applyThinkingFinished(parts, event));
}

export function applyAssistantTextDelta(
  messages: AssistantMessage[],
  event: Extract<AiChatEvent, { kind: 'textDelta' }>,
): AssistantMessage[] {
  return updateAssistantParts(messages, (parts) => applyTextDelta(parts, event));
}

export function applyAssistantToolCallStarted(
  messages: AssistantMessage[],
  event: Extract<AiChatEvent, { kind: 'toolCallStarted' }>,
): AssistantMessage[] {
  const firstRun = event.tool === 'list_tools' && !hasPriorCatalogueCall(messages);
  return updateAssistantParts(messages, (parts) =>
    applyToolCallStarted(parts, {
      callId: event.callId,
      round: event.round,
      callsInRound: event.callsInRound,
      tool: event.tool,
      target: event.target,
      input: event.input,
      firstRun: firstRun,
    }),
  );
}

export function applyAssistantToolCallFinished(
  state: Pick<AssistantData, 'messages' | 'knownReferences'>,
  event: Extract<AiChatEvent, { kind: 'toolCallFinished' }>,
): Pick<AssistantData, 'messages' | 'knownReferences'> {
  return {
    messages: updateAssistantParts(state.messages, (parts) => applyToolCallFinished(parts, event)),
    knownReferences: mergeKnownReferences(state.knownReferences, event.references),
  };
}

export function applyAssistantCompactionStarted(
  messages: AssistantMessage[],
  event: Extract<AiChatEvent, { kind: 'compactionStarted' }>,
): AssistantMessage[] {
  const startedAtMillis = getTime(new Date());
  return updateAssistantParts(messages, (parts) =>
    applyCompactionStarted(parts, {
      partId: event.partId,
      scope: event.scope,
      round: event.round,
      startedAtMillis: startedAtMillis,
    }),
  );
}

export function applyAssistantCompactionFinished(
  messages: AssistantMessage[],
  event: Extract<AiChatEvent, { kind: 'compactionFinished' }>,
): AssistantMessage[] {
  return updateAssistantParts(messages, (parts) => applyCompactionFinished(parts, event));
}

export function applyAssistantSources(
  state: Pick<AssistantData, 'messages' | 'knownReferences'>,
  sources: AiChatSource[],
): Pick<AssistantData, 'messages' | 'knownReferences'> {
  return {
    messages: withLastAssistant(state.messages, (entry) => ({
      ...entry,
      sources: sources,
    })),
    knownReferences: mergeKnownReferences(
      state.knownReferences,
      sources.map((source) => source.reference),
    ),
  };
}

export function finishAssistantExchange(
  messages: AssistantMessage[],
  payload: {
    outcome: AiChatOutcome;
    finalRound: number | null;
    errorKind: AiChatErrorKind | null;
    errorMessage: string | null;
  },
): Partial<AssistantData> {
  return {
    activeRequestId: null,
    messages: withLastAssistant(messages, (entry) => ({
      ...entry,
      parts: settlePartsOnOutcome(entry.parts, payload.outcome),
      outcome: payload.outcome,
      finalRound: payload.finalRound,
      errorKind: payload.errorKind,
      errorMessage: payload.errorMessage,
      modelWait: null,
      streaming: false,
      sources: payload.outcome === 'stopped' ? [] : entry.sources,
    })),
  };
}

export function stepAssistantHistoryPrevious(state: AssistantData): Partial<AssistantData> | null {
  const asked = userQuestions(state.messages);
  if (asked.length === 0) return null;
  const cursor =
    state.historyCursor === null ? asked.length - 1 : Math.max(0, state.historyCursor - 1);
  return {
    historyCursor: cursor,
    displacedDraft: state.historyCursor === null ? state.draft : state.displacedDraft,
    draft: asked[cursor],
  };
}

export function stepAssistantHistoryNext(state: AssistantData): Partial<AssistantData> | null {
  if (state.historyCursor === null) return null;
  const asked = userQuestions(state.messages);
  if (state.historyCursor >= asked.length - 1) {
    return {
      historyCursor: null,
      displacedDraft: null,
      draft: state.displacedDraft ?? '',
    };
  }
  const cursor = state.historyCursor + 1;
  return { historyCursor: cursor, draft: asked[cursor] };
}
