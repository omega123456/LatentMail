import { beforeEach, expect, it, vi } from 'vitest';
import { waitFor } from '@testing-library/react';
import { getTime, parseISO } from 'date-fns';
import { ipc } from '@/tests/ipc-mock';
import { isStreaming, QUESTION_LIMIT, useAssistantStore } from '@/stores/assistant';
import { useSelectionStore } from '@/stores/selection';
import { captureConsole } from '@/tests/console';

const QUESTION_AND_ANSWER = 2;
const RETRY_EXCHANGES = 4;
const KNOWN_REFERENCE = 5;

function reset() {
  useSelectionStore.setState({ activeThreadId: null });
  useAssistantStore.setState({
    sessionId: 'session-1',
    accountId: 'account-1',
    messages: [],
    activeRequestId: null,
    cancelPending: false,
    draft: '',
    historyCursor: null,
    displacedDraft: null,
    knownReferences: [],
    disclosureOverrides: {},
    followBottom: true,
  });
}

async function askAndSettle(question: string, requestId = 'request-1') {
  ipc.override('start_ai_chat', requestId);
  useAssistantStore.getState().ask(question);
  await waitFor(() => expect(useAssistantStore.getState().activeRequestId).toBe(requestId));
}

beforeEach(reset);

it('appends the question and streaming answer, passes openThreadId, and records request id', async () => {
  const start = vi.fn(() => 'request-1');
  ipc.override('start_ai_chat', start);
  useSelectionStore.setState({ activeThreadId: 'thread-open' });
  useAssistantStore.getState().ask('  what is the deadline  ');
  await waitFor(() => expect(useAssistantStore.getState().activeRequestId).toBe('request-1'));
  expect(start).toHaveBeenCalledWith({
    accountId: 'account-1',
    sessionId: 'session-1',
    question: 'what is the deadline',
    openThreadId: 'thread-open',
  });
  const { messages } = useAssistantStore.getState();
  expect(messages.map((message) => message.role)).toEqual(['user', 'assistant']);
  expect(messages[0].text).toBe('what is the deadline');
  expect(messages[1].streaming).toBe(true);
  expect(isStreaming(messages)).toBe(true);
  expect(useAssistantStore.getState().draft).toBe('');
});

it('refuses a blank question, an over-long question, and a second concurrent question', async () => {
  const start = vi.fn(() => 'request-1');
  ipc.override('start_ai_chat', start);
  useAssistantStore.getState().ask('   ');
  useAssistantStore.getState().ask('q'.repeat(QUESTION_LIMIT + 1));
  expect(start).not.toHaveBeenCalled();
  useAssistantStore.getState().ask('first');
  useAssistantStore.getState().ask('second');
  await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
  expect(useAssistantStore.getState().messages).toHaveLength(QUESTION_AND_ANSWER);
});

it('reports a failed start as the answer error and allows retry as a new exchange', async () => {
  const consoleError = captureConsole('error');
  ipc.override('start_ai_chat', () => {
    throw new Error('Assistant is not ready');
  });
  useAssistantStore.getState().ask('what is the deadline');
  await waitFor(() =>
    expect(useAssistantStore.getState().messages[1].errorMessage).toContain(
      'Assistant is not ready',
    ),
  );
  expect(useAssistantStore.getState().messages[1].outcome).toBe('failed');
  expect(isStreaming(useAssistantStore.getState().messages)).toBe(false);
  expect(consoleError).toHaveBeenCalledWith('ipc start_ai_chat failed: Assistant is not ready');

  ipc.override('start_ai_chat', 'request-retry');
  useAssistantStore.getState().retry('what is the deadline');
  await waitFor(() => expect(useAssistantStore.getState().activeRequestId).toBe('request-retry'));
  expect(useAssistantStore.getState().messages).toHaveLength(RETRY_EXCHANGES);
});

it('streams parts, accumulates known references, and drops sources on stop', async () => {
  await askAndSettle('what is the deadline');
  const source = {
    reference: KNOWN_REFERENCE,
    senderName: 'Priya Raman',
    senderAddress: 'priya@example.com',
    subject: 'Q3 budget',
    sentAtMillis: getTime(parseISO('2026-08-10T09:00:00Z')),
    messageId: 'message-1',
    threadId: 'thread-1',
  };
  useAssistantStore.getState().textDelta({
    requestId: 'request-1',
    sessionId: 'session-1',
    accountId: 'account-1',
    kind: 'textDelta',
    partId: 'text-1',
    round: 1,
    text: 'The deadline is Friday [5].',
  });
  useAssistantStore.getState().setSources([source]);
  useAssistantStore.getState().finish({
    outcome: 'complete',
    finalRound: 1,
    errorKind: null,
  });
  expect(useAssistantStore.getState().messages[1].text).toBe('The deadline is Friday [5].');
  expect(useAssistantStore.getState().messages[1].sources).toEqual([source]);
  expect(useAssistantStore.getState().knownReferences).toEqual([KNOWN_REFERENCE]);

  await askAndSettle('and who owns it', 'request-2');
  useAssistantStore.getState().textDelta({
    requestId: 'request-2',
    sessionId: 'session-1',
    accountId: 'account-1',
    kind: 'textDelta',
    partId: 'text-2',
    round: 1,
    text: 'Priya',
  });
  useAssistantStore.getState().setSources([source]);
  useAssistantStore.getState().finish({
    outcome: 'stopped',
    finalRound: 1,
    errorKind: null,
  });
  const last = useAssistantStore.getState().messages.at(-1);
  expect(last?.text).toBe('Priya');
  expect(last?.sources).toEqual([]);
  expect(last?.outcome).toBe('stopped');
  expect(useAssistantStore.getState().activeRequestId).toBeNull();
});

it('cancels the running request through the command and stops streaming', async () => {
  await askAndSettle('what is the deadline');
  const cancel = vi.fn(() => true);
  ipc.override('cancel_ai_chat', cancel);
  useAssistantStore.getState().stop();
  expect(cancel).toHaveBeenCalledWith({ requestId: 'request-1' });
  expect(isStreaming(useAssistantStore.getState().messages)).toBe(false);
  expect(useAssistantStore.getState().messages[1].outcome).toBe('stopped');
  useAssistantStore.getState().stop();
  expect(cancel).toHaveBeenCalledTimes(1);
});

it('cancels a request whose identity has not arrived yet as soon as it does', async () => {
  const cancel = vi.fn(() => true);
  ipc.override('cancel_ai_chat', cancel);
  ipc.override('start_ai_chat', 'request-late');
  useAssistantStore.getState().ask('what is the deadline');
  useAssistantStore.getState().stop();
  expect(useAssistantStore.getState().cancelPending).toBe(true);
  await waitFor(() => expect(cancel).toHaveBeenCalledWith({ requestId: 'request-late' }));
  expect(useAssistantStore.getState().activeRequestId).toBeNull();
  expect(useAssistantStore.getState().cancelPending).toBe(false);
});

it('cancels a request identity that belongs to a session already replaced', async () => {
  const cancel = vi.fn(() => true);
  ipc.override('cancel_ai_chat', cancel);
  ipc.override('start_ai_chat', 'request-stale');
  useAssistantStore.getState().ask('what is the deadline');
  useAssistantStore.getState().newChat();
  await waitFor(() => expect(cancel).toHaveBeenCalledWith({ requestId: 'request-stale' }));
  expect(useAssistantStore.getState().messages).toHaveLength(0);
  expect(useAssistantStore.getState().activeRequestId).toBeNull();
});

it('reports a start failure for a replaced session against nothing', async () => {
  const consoleError = captureConsole('error');
  ipc.override('start_ai_chat', () => {
    throw new Error('gone');
  });
  useAssistantStore.getState().ask('what is the deadline');
  const sessionId = useAssistantStore.getState().sessionId;
  useAssistantStore.getState().newChat();
  await waitFor(() => expect(useAssistantStore.getState().sessionId).not.toBe(sessionId));
  expect(useAssistantStore.getState().messages).toHaveLength(0);
  expect(consoleError).toHaveBeenCalledWith('ipc start_ai_chat failed: gone');
});

it('starts a new session for a new account, keeps one for the same account, and detaches on removal', async () => {
  await askAndSettle('what is the deadline');
  const sessionId = useAssistantStore.getState().sessionId;
  useAssistantStore.getState().selectAccount('account-1');
  expect(useAssistantStore.getState().sessionId).toBe(sessionId);
  expect(useAssistantStore.getState().messages).toHaveLength(QUESTION_AND_ANSWER);

  ipc.override('cancel_ai_chat', true);
  useAssistantStore.getState().selectAccount('account-2');
  expect(useAssistantStore.getState().accountId).toBe('account-2');
  expect(useAssistantStore.getState().messages).toHaveLength(0);
  expect(useAssistantStore.getState().sessionId).not.toBe(sessionId);

  useAssistantStore.getState().detachAccount();
  expect(useAssistantStore.getState().accountId).toBeNull();
});

it('walks prompt history and restores the draft displaced by browsing', async () => {
  await askAndSettle('first question');
  useAssistantStore.getState().finish({ outcome: 'complete', finalRound: 1, errorKind: null });
  await askAndSettle('second question', 'request-2');
  useAssistantStore.getState().finish({ outcome: 'complete', finalRound: 1, errorKind: null });
  useAssistantStore.getState().setDraft('unsent draft');

  useAssistantStore.getState().historyPrevious();
  expect(useAssistantStore.getState().draft).toBe('second question');
  useAssistantStore.getState().historyPrevious();
  expect(useAssistantStore.getState().draft).toBe('first question');
  useAssistantStore.getState().historyPrevious();
  expect(useAssistantStore.getState().draft).toBe('first question');
  useAssistantStore.getState().historyNext();
  expect(useAssistantStore.getState().draft).toBe('second question');
  useAssistantStore.getState().historyNext();
  expect(useAssistantStore.getState().draft).toBe('unsent draft');
  expect(useAssistantStore.getState().historyCursor).toBeNull();
});

it('leaves the draft alone when there is no history to walk', () => {
  useAssistantStore.getState().setDraft('only a draft');
  useAssistantStore.getState().historyPrevious();
  useAssistantStore.getState().historyNext();
  expect(useAssistantStore.getState().draft).toBe('only a draft');
});

it('toggles disclosures and tracks followBottom', () => {
  useAssistantStore.getState().toggleDisclosure('round-1', true);
  expect(useAssistantStore.getState().disclosureOverrides['round-1']).toBe(false);
  useAssistantStore.getState().toggleDisclosure('round-1', false);
  expect(useAssistantStore.getState().disclosureOverrides['round-1']).toBe(true);
  useAssistantStore.getState().setFollowBottom(false);
  expect(useAssistantStore.getState().followBottom).toBe(false);
});

it('refuses to ask before an account is chosen', () => {
  const start = vi.fn(() => 'request-1');
  ipc.override('start_ai_chat', start);
  useAssistantStore.setState({ accountId: null });
  useAssistantStore.getState().ask('what is the deadline');
  expect(start).not.toHaveBeenCalled();
});

it('ignores deltas and sources when no assistant message exists', () => {
  useAssistantStore.getState().textDelta({
    requestId: 'request-1',
    sessionId: 'session-1',
    accountId: 'account-1',
    kind: 'textDelta',
    partId: 'text-1',
    round: 1,
    text: 'orphan',
  });
  useAssistantStore.getState().setSources([]);
  useAssistantStore.getState().finish({ outcome: 'complete', finalRound: 1, errorKind: null });
  expect(useAssistantStore.getState().messages).toHaveLength(0);
});
