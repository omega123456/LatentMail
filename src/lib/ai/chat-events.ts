import { useEffect } from 'react';
import { listenUntilDisposed } from '@/lib/ipc/listen-managed';
import { isStreaming, useAssistantStore } from '@/stores/assistant';
import type { AiChatEvent } from '@/lib/types/ipc';

type AssistantStoreState = ReturnType<typeof useAssistantStore.getState>;

type ChatEventHandlers = {
  [Kind in AiChatEvent['kind']]: (
    state: AssistantStoreState,
    event: Extract<AiChatEvent, { kind: Kind }>,
  ) => void;
};

const CHAT_EVENT_HANDLERS: ChatEventHandlers = {
  started: (state, event) => state.adoptRequest(event.requestId),
  contextUsage: (state, event) => state.setContextUsage(event),
  modelWaiting: (state, event) => state.modelWaiting(event),
  thinkingDelta: (state, event) => {
    state.adoptRequest(event.requestId);
    state.thinkingDelta(event);
  },
  thinkingFinished: (state, event) => {
    state.adoptRequest(event.requestId);
    state.thinkingFinished(event);
  },
  textDelta: (state, event) => {
    state.adoptRequest(event.requestId);
    state.textDelta(event);
  },
  toolCallStarted: (state, event) => {
    state.adoptRequest(event.requestId);
    state.toolCallStarted(event);
  },
  toolCallFinished: (state, event) => {
    state.adoptRequest(event.requestId);
    state.toolCallFinished(event);
  },
  compactionStarted: (state, event) => {
    state.adoptRequest(event.requestId);
    state.compactionStarted(event);
  },
  compactionFinished: (state, event) => {
    state.adoptRequest(event.requestId);
    state.compactionFinished(event);
  },
  sources: (state, event) => {
    state.adoptRequest(event.requestId);
    state.setSources(event.sources);
  },
  done: (state, event) =>
    state.finish({
      outcome: event.outcome,
      finalRound: event.finalRound,
      errorKind: event.error?.kind ?? null,
      errorMessage: null,
    }),
};

function matchesActiveSession(state: AssistantStoreState, event: AiChatEvent): boolean {
  const sameSession = event.sessionId === state.sessionId && event.accountId === state.accountId;
  if (!sameSession) return false;
  if (!isStreaming(state.messages)) return false;
  if (state.activeRequestId === null) return event.kind !== 'modelWaiting';
  return state.activeRequestId === event.requestId;
}

export function handleAssistantChatEvent(event: AiChatEvent) {
  const state = useAssistantStore.getState();
  if (!matchesActiveSession(state, event)) return;
  const handler = CHAT_EVENT_HANDLERS[event.kind] as (
    current: AssistantStoreState,
    payload: AiChatEvent,
  ) => void;
  handler(state, event);
}

export function AssistantChatEvents() {
  useEffect(() => listenUntilDisposed('ai-chat://event', handleAssistantChatEvent), []);
  return null;
}
