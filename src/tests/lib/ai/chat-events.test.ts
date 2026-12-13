import { beforeEach, expect, it } from 'vitest';
import { act, render, waitFor } from '@testing-library/react';
import { createElement } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { getTime, parseISO, secondsToMilliseconds } from 'date-fns';
import { ipc } from '@/tests/ipc-mock';
import { AssistantChatEvents, handleAssistantChatEvent } from '@/lib/ai/chat-events';
import { EventBridge } from '@/lib/query/event-bridge';
import { useAssistantStore, type AssistantMessage } from '@/stores/assistant';
import type { AiChatEvent } from '@/lib/types/ipc';

const REFERENCE_EIGHT = 8;
const THINKING_SECONDS = 2;
const TOOL_MS = 300;
const BEFORE_COUNT = 12;
const AFTER_COUNT = 1;
const FINAL_ROUND = 2;

const source = {
  reference: REFERENCE_EIGHT,
  senderName: 'Priya Raman',
  senderAddress: 'priya@example.com',
  subject: 'Q3 budget',
  sentAtMillis: getTime(parseISO('2026-08-11T09:12:00Z')),
  messageId: 'message-1',
  threadId: 'thread-1',
};

function streamingMessages(): AssistantMessage[] {
  return [
    {
      id: 'user-1',
      role: 'user',
      text: 'what is the deadline',
      parts: [],
      outcome: 'complete',
      errorKind: null,
      errorMessage: null,
      sources: [],
      finalRound: null,
      modelWait: null,
      streaming: false,
      createdAt: 0,
    },
    {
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
    },
  ];
}

function identity(overrides: Partial<AiChatEvent> = {}) {
  return {
    requestId: 'request-1',
    sessionId: 'session-1',
    accountId: 'account-1',
    ...overrides,
  };
}

beforeEach(() => {
  useAssistantStore.setState({
    sessionId: 'session-1',
    accountId: 'account-1',
    messages: streamingMessages(),
    activeRequestId: 'request-1',
    cancelPending: false,
    draft: '',
    historyCursor: null,
    displacedDraft: null,
    knownReferences: [],
    disclosureOverrides: {},
    followBottom: true,
  });
});

function toolEvents(): AiChatEvent[] {
  return [
    {
      ...identity(),
      kind: 'toolCallStarted',
      callId: 'c-1',
      round: 1,
      callsInRound: 1,
      tool: 'search_messages',
      target: 'budget',
      input: { query: 'budget' },
    },
    {
      ...identity(),
      kind: 'toolCallFinished',
      callId: 'c-1',
      round: 1,
      outcome: 'done',
      count: 1,
      preview: ['[8] Q3 budget'],
      moreCount: 0,
      references: [REFERENCE_EIGHT],
      error: null,
      durationMillis: TOOL_MS,
      catalogue: null,
    },
  ];
}

function fullEventSequence(): AiChatEvent[] {
  return [
    { ...identity(), kind: 'started' },
    {
      ...identity(),
      kind: 'compactionStarted',
      partId: 'cmp-1',
      scope: 'earlierQuestions',
      round: null,
    },
    {
      ...identity(),
      kind: 'compactionFinished',
      partId: 'cmp-1',
      mode: 'summarised',
      messagesBefore: BEFORE_COUNT,
      messagesAfter: AFTER_COUNT,
      summary: 'Summary text',
      foldsEarlierSummary: false,
    },
    { ...identity(), kind: 'thinkingDelta', partId: 'th-1', round: 1, text: 'Check mail.' },
    {
      ...identity(),
      kind: 'thinkingFinished',
      partId: 'th-1',
      round: 1,
      durationMillis: secondsToMilliseconds(THINKING_SECONDS),
      returned: true,
    },
    ...toolEvents(),
    {
      ...identity(),
      kind: 'textDelta',
      partId: 'tx-1',
      round: FINAL_ROUND,
      text: 'The deadline is Friday [8].',
    },
    { ...identity(), kind: 'sources', sources: [source] },
    { ...identity(), kind: 'done', outcome: 'complete', finalRound: FINAL_ROUND, error: null },
  ];
}

it('routes every harness event kind into the message parts, references, sources and terminal state', () => {
  for (const event of fullEventSequence()) {
    handleAssistantChatEvent(event);
  }
  const message = useAssistantStore.getState().messages[1];
  expect(message.text).toBe('The deadline is Friday [8].');
  expect(message.sources).toEqual([source]);
  expect(message.outcome).toBe('complete');
  expect(message.finalRound).toBe(FINAL_ROUND);
  expect(message.streaming).toBe(false);
  expect(useAssistantStore.getState().knownReferences).toEqual([REFERENCE_EIGHT]);
  expect(useAssistantStore.getState().activeRequestId).toBeNull();
});

it('clears a wait when output, a tool or compaction starts, and on terminal events', () => {
  const wait = { ...identity(), kind: 'modelWaiting', phase: 'model', round: 1 } as const;
  const events = fullEventSequence().filter((event) =>
    ['thinkingDelta', 'textDelta', 'toolCallStarted', 'compactionStarted', 'done'].includes(
      event.kind,
    ),
  );
  for (const event of events) {
    handleAssistantChatEvent(wait);
    expect(useAssistantStore.getState().messages[1].modelWait).toEqual(wait);
    handleAssistantChatEvent(event);
    expect(useAssistantStore.getState().messages[1].modelWait).toBeNull();
  }
});

it('adopts the request identity from the first event when the command has not returned yet', () => {
  useAssistantStore.setState({ activeRequestId: null });
  handleAssistantChatEvent({ ...identity(), kind: 'started' });
  expect(useAssistantStore.getState().activeRequestId).toBe('request-1');
});

it('rejects events from a stale request, another session, or another account', () => {
  handleAssistantChatEvent({
    ...identity({ requestId: 'request-old' }),
    kind: 'textDelta',
    partId: 'tx-1',
    round: 1,
    text: 'stale',
  });
  handleAssistantChatEvent({
    ...identity({ sessionId: 'session-old' }),
    kind: 'textDelta',
    partId: 'tx-1',
    round: 1,
    text: 'stale',
  });
  handleAssistantChatEvent({
    ...identity({ accountId: 'account-2' }),
    kind: 'textDelta',
    partId: 'tx-1',
    round: 1,
    text: 'stale',
  });
  expect(useAssistantStore.getState().messages[1].text).toBe('');
});

it('rejects events that arrive after the request was stopped', () => {
  useAssistantStore.getState().finish({ outcome: 'stopped', finalRound: null, errorKind: null });
  handleAssistantChatEvent({
    ...identity(),
    kind: 'textDelta',
    partId: 'tx-1',
    round: 1,
    text: 'late text',
  });
  handleAssistantChatEvent({ ...identity(), kind: 'sources', sources: [source] });
  handleAssistantChatEvent({
    ...identity(),
    kind: 'done',
    outcome: 'failed',
    finalRound: 1,
    error: { kind: 'providerError' },
  });
  const message = useAssistantStore.getState().messages[1];
  expect(message.text).toBe('');
  expect(message.sources).toEqual([]);
  expect(message.errorKind).toBeNull();
});

it('subscribes while mounted and stops on unmount', async () => {
  const { unmount } = render(createElement(AssistantChatEvents));
  await waitFor(() =>
    expect(ipc.tauriListen).toHaveBeenCalledWith('ai-chat://event', expect.any(Function)),
  );
  act(() => {
    ipc.emit('ai-chat://event', {
      ...identity(),
      kind: 'textDelta',
      partId: 'tx-1',
      round: 1,
      text: 'through the listener',
    });
  });
  expect(useAssistantStore.getState().messages[1].text).toBe('through the listener');
  unmount();
  act(() => {
    ipc.emit('ai-chat://event', {
      ...identity(),
      kind: 'textDelta',
      partId: 'tx-1',
      round: 1,
      text: ' more',
    });
  });
  expect(useAssistantStore.getState().messages[1].text).toBe('through the listener');
});

it('keeps chat content out of the application log because the bridge never subscribes to it', async () => {
  const client = new QueryClient();
  render(createElement(QueryClientProvider, { client }, createElement(EventBridge)));
  await waitFor(() => expect(ipc.tauriListen).toHaveBeenCalled());
  act(() => {
    ipc.emit('ai-chat://event', {
      ...identity(),
      kind: 'textDelta',
      partId: 'tx-1',
      round: 1,
      text: 'secret answer text',
    });
  });
  const logged = ipc.tauriInvoke.mock.calls.filter(([command]) => command === 'write_frontend_log');
  expect(logged.some(([, request]) => JSON.stringify(request).includes('secret answer text'))).toBe(
    false,
  );
  expect(ipc.tauriListen.mock.calls.some(([event]) => event === 'ai-chat://event')).toBe(false);
  client.clear();
});
