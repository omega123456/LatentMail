import { create } from 'zustand';
import { invoke } from '@/lib/ipc/commands';
import type {
  AiChatErrorKind,
  AiChatEvent,
  AiChatOutcome,
  AiChatSource,
  ThinkingLevel,
} from '@/lib/types/ipc';
import { useSelectionStore } from './selection';
import {
  toggleDisclosureOverride,
  type AssistantMessagePart,
  type AssistantOutcome,
} from './assistant/parts';
import {
  applyAssistantCompactionFinished,
  applyAssistantCompactionStarted,
  applyAssistantModelWait,
  applyAssistantSources,
  applyAssistantTextDelta,
  applyAssistantThinkingDelta,
  applyAssistantThinkingFinished,
  applyAssistantToolCallFinished,
  applyAssistantToolCallStarted,
  beginAssistantExchange,
  createEmptyAssistantSession,
  finishAssistantExchange,
  stepAssistantHistoryNext,
  stepAssistantHistoryPrevious,
  type AssistantData,
} from './assistant/transitions';

export const QUESTION_LIMIT = 2000;

export type AssistantRole = 'user' | 'assistant';

export type AssistantMessage = {
  id: string;
  role: AssistantRole;
  text: string;
  parts: AssistantMessagePart[];
  outcome: AssistantOutcome;
  errorKind: AiChatErrorKind | null;
  errorMessage: string | null;
  sources: AiChatSource[];
  finalRound: number | null;
  modelWait: Extract<AiChatEvent, { kind: 'modelWaiting' }> | null;
  streaming: boolean;
  createdAt: number;
};

type AssistantFinishPayload = {
  outcome: AiChatOutcome;
  finalRound: number | null;
  errorKind: AiChatErrorKind | null;
  errorMessage?: string | null;
};

type AssistantState = AssistantData & {
  setThinkingOverride: (level: ThinkingLevel | undefined) => void;
  setContextUsage: (event: Extract<AiChatEvent, { kind: 'contextUsage' }>) => void;
  setDraft: (draft: string) => void;
  setFollowBottom: (followBottom: boolean) => void;
  toggleDisclosure: (key: string, currentExpanded: boolean) => void;
  selectAccount: (accountId: string) => void;
  newChat: () => void;
  detachAccount: () => void;
  ask: (question: string) => void;
  retry: (question: string) => void;
  stop: () => void;
  adoptRequest: (requestId: string) => void;
  modelWaiting: (event: Extract<AiChatEvent, { kind: 'modelWaiting' }>) => void;
  thinkingDelta: (event: Extract<AiChatEvent, { kind: 'thinkingDelta' }>) => void;
  thinkingFinished: (event: Extract<AiChatEvent, { kind: 'thinkingFinished' }>) => void;
  textDelta: (event: Extract<AiChatEvent, { kind: 'textDelta' }>) => void;
  toolCallStarted: (event: Extract<AiChatEvent, { kind: 'toolCallStarted' }>) => void;
  toolCallFinished: (event: Extract<AiChatEvent, { kind: 'toolCallFinished' }>) => void;
  compactionStarted: (event: Extract<AiChatEvent, { kind: 'compactionStarted' }>) => void;
  compactionFinished: (event: Extract<AiChatEvent, { kind: 'compactionFinished' }>) => void;
  setSources: (sources: AiChatSource[]) => void;
  finish: (payload: AssistantFinishPayload) => void;
  historyPrevious: () => void;
  historyNext: () => void;
};

type StoreSet = (
  partial: Partial<AssistantState> | ((state: AssistantState) => Partial<AssistantState>),
) => void;
type StoreGet = () => AssistantState;

export function isStreaming(messages: AssistantMessage[]) {
  return messages.some((entry) => entry.streaming);
}

function cancelInFlightRequest(activeRequestId: string | null, markPending: () => void) {
  if (activeRequestId === null) {
    markPending();
    return;
  }
  void invoke('cancel_ai_chat', { requestId: activeRequestId });
}

function canAskQuestion(messages: AssistantMessage[], text: string): boolean {
  const hasValidLength = text.length > 0 && text.length <= QUESTION_LIMIT;
  return hasValidLength && !isStreaming(messages);
}

function startChatRequest(set: StoreSet, get: StoreGet, question: string) {
  const { accountId, sessionId, messages, thinkingOverride } = get();
  const text = question.trim();
  if (accountId === null || !canAskQuestion(messages, text)) return;
  const openThreadId = useSelectionStore.getState().activeThreadId;
  set(beginAssistantExchange(messages, text));
  void invoke('start_ai_chat', {
    accountId: accountId,
    sessionId: sessionId,
    question: text,
    openThreadId: openThreadId,
    thinkingOverride: thinkingOverride,
  })
    .then((requestId) => {
      if (get().sessionId !== sessionId) {
        void invoke('cancel_ai_chat', { requestId });
        return;
      }
      if (get().cancelPending) {
        set({ cancelPending: false });
        void invoke('cancel_ai_chat', { requestId });
        return;
      }
      set({ activeRequestId: requestId });
    })
    .catch((reason: unknown) => {
      if (get().sessionId !== sessionId) return;
      get().finish({
        outcome: 'failed',
        finalRound: null,
        errorKind: null,
        errorMessage: String(reason),
      });
    });
}

function buildEventActions(set: StoreSet) {
  return {
    adoptRequest: (requestId: string) => set({ activeRequestId: requestId }),
    modelWaiting: (event: Extract<AiChatEvent, { kind: 'modelWaiting' }>) =>
      set((state) => ({ messages: applyAssistantModelWait(state.messages, event) })),
    thinkingDelta: (event: Extract<AiChatEvent, { kind: 'thinkingDelta' }>) =>
      set((state) => ({ messages: applyAssistantThinkingDelta(state.messages, event) })),
    thinkingFinished: (event: Extract<AiChatEvent, { kind: 'thinkingFinished' }>) =>
      set((state) => ({ messages: applyAssistantThinkingFinished(state.messages, event) })),
    textDelta: (event: Extract<AiChatEvent, { kind: 'textDelta' }>) =>
      set((state) => ({ messages: applyAssistantTextDelta(state.messages, event) })),
    toolCallStarted: (event: Extract<AiChatEvent, { kind: 'toolCallStarted' }>) =>
      set((state) => ({ messages: applyAssistantToolCallStarted(state.messages, event) })),
    toolCallFinished: (event: Extract<AiChatEvent, { kind: 'toolCallFinished' }>) =>
      set((state) => applyAssistantToolCallFinished(state, event)),
    compactionStarted: (event: Extract<AiChatEvent, { kind: 'compactionStarted' }>) =>
      set((state) => ({ messages: applyAssistantCompactionStarted(state.messages, event) })),
    compactionFinished: (event: Extract<AiChatEvent, { kind: 'compactionFinished' }>) =>
      set((state) => ({ messages: applyAssistantCompactionFinished(state.messages, event) })),
    setSources: (sources: AiChatSource[]) => set((state) => applyAssistantSources(state, sources)),
    finish: (payload: AssistantFinishPayload) =>
      set((state) =>
        finishAssistantExchange(state.messages, {
          outcome: payload.outcome,
          finalRound: payload.finalRound,
          errorKind: payload.errorKind,
          errorMessage: payload.errorMessage ?? null,
        }),
      ),
  };
}

export const useAssistantStore = create<AssistantState>((set, get) => ({
  ...createEmptyAssistantSession(null),
  setThinkingOverride: (thinkingOverride) => set({ thinkingOverride }),
  setContextUsage: (event) => set({ activeRequestId: event.requestId, contextUsage: event }),
  setDraft: (draft) => set({ draft }),
  setFollowBottom: (followBottom) => set({ followBottom }),
  toggleDisclosure: (key, currentExpanded) =>
    set((state) => ({
      disclosureOverrides: toggleDisclosureOverride(
        state.disclosureOverrides,
        key,
        currentExpanded,
      ),
    })),
  selectAccount: (accountId) => {
    if (get().accountId === accountId) return;
    get().stop();
    set(createEmptyAssistantSession(accountId));
  },
  newChat: () => {
    get().stop();
    set(createEmptyAssistantSession(get().accountId));
  },
  detachAccount: () => {
    get().stop();
    set(createEmptyAssistantSession(null));
  },
  ask: (question) => startChatRequest(set, get, question),
  retry: (question) => startChatRequest(set, get, question),
  stop: () => {
    const { activeRequestId, messages } = get();
    if (!isStreaming(messages)) return;
    cancelInFlightRequest(activeRequestId, () => set({ cancelPending: true }));
    get().finish({ outcome: 'stopped', finalRound: null, errorKind: null, errorMessage: null });
  },
  ...buildEventActions(set),
  historyPrevious: () => {
    const next = stepAssistantHistoryPrevious(get());
    if (next) set(next);
  },
  historyNext: () => {
    const next = stepAssistantHistoryNext(get());
    if (next) set(next);
  },
}));
