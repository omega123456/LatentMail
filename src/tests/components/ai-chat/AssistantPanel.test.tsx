import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import { AssistantPanel, unavailableCause } from '@/components/ai-chat/AssistantPanel';
import { renderWithQueryClient } from '@/tests/render-with-query-client';
import { ipc } from '@/tests/ipc-mock';
import { getTime, parseISO } from 'date-fns';
import { useAssistantStore } from '@/stores/assistant';
import { useSelectionStore } from '@/stores/selection';
import { useSearchStore } from '@/stores/search';
import type { AiConfig, AiIndexStatus } from '@/lib/types/ipc';
import { AssistantChatEvents } from '@/lib/ai/chat-events';
import { captureConsole } from '@/tests/console';
import { DEFAULT_CONTEXT_WINDOW_TOKENS } from '../../ai-config-defaults';

const AVAILABLE_MODEL_COUNT = 4;
const CLOSE_REQUESTS = 2;
const QUESTION_AND_ANSWER = 2;
const INITIAL_CHECK_AND_RETRY = 2;

const config = (overrides: Partial<AiConfig> = {}): AiConfig => ({
  accountId: 'account-1',
  email: 'alex@example.com',
  displayName: 'Alex',
  enabled: true,
  baseUrl: 'https://api.example.com/v1',
  embeddingBaseUrl: null,
  chatModel: 'chat',
  embeddingModel: 'embedding',
  embeddingDimensions: 768,
  hasApiKey: true,
  hasEmbeddingApiKey: false,
  indexPaused: false,
  thinkingLevel: 'none',
  thinkingBudgetTokens: null,
  contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
  ...overrides,
});

const status = (overrides: Partial<AiIndexStatus> = {}): AiIndexStatus => ({
  accountId: 'account-1',
  state: 'complete',
  indexed: 8600,
  total: 8600,
  indexedMessages: 8600,
  totalEligibleMessages: 8600,
  indexedPassages: 12000,
  paused: false,
  error: null,
  ...overrides,
});

function ready(overrides: { config?: Partial<AiConfig>; status?: Partial<AiIndexStatus> } = {}) {
  ipc.override('read_ai_configs', [config(overrides.config)]);
  ipc.override('read_ai_index_status', [status(overrides.status)]);
  ipc.override('test_ai_connection', AVAILABLE_MODEL_COUNT);
}

function renderPanel(onClose = vi.fn(), onOpenAiSettings = vi.fn()) {
  return {
    onClose,
    onOpenAiSettings,
    ...renderWithQueryClient(
      <AssistantPanel
        accountId="account-1"
        onClose={onClose}
        onOpenAiSettings={onOpenAiSettings}
      />,
    ),
  };
}

beforeEach(() => {
  act(() => {
    useSelectionStore.setState({ activeThreadId: null });
    useAssistantStore.setState({
      sessionId: 'session-1',
      accountId: null,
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
  });
});

it('maps readiness gaps without blocking on index status', () => {
  expect(unavailableCause(undefined, true)).toBe('disabled');
  expect(unavailableCause(config({ enabled: false }), true)).toBe('disabled');
  expect(unavailableCause(config({ baseUrl: null }), true)).toBe('noApiRoot');
  expect(unavailableCause(config({ chatModel: null }), true)).toBe('noChatModel');
  expect(unavailableCause(config(), false)).toBe('unreachable');
  expect(unavailableCause(config(), true)).toBeNull();
});

it('opens ready even without a semantic index, focuses the prompt, and shows the non-blocking hint', async () => {
  const user = userEvent.setup();
  ipc.override('read_ai_configs', [config({ embeddingModel: null })]);
  ipc.override('read_ai_index_status', []);
  ipc.override('test_ai_connection', AVAILABLE_MODEL_COUNT);
  const { onOpenAiSettings } = renderPanel();
  expect(await screen.findByRole('button', { name: 'New chat' })).toBeInTheDocument();
  await waitFor(() => expect(screen.getByLabelText('Ask a question')).toHaveFocus());
  expect(
    screen.getByText('Semantic search is off. Start the index in AI settings to turn it on.'),
  ).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open AI settings' }));
  expect(onOpenAiSettings).toHaveBeenCalledTimes(1);
});

it('asks the context-aware example question and passes openThreadId', async () => {
  const user = userEvent.setup();
  ready();
  const start = vi.fn(() => 'request-1');
  ipc.override('start_ai_chat', start);
  renderPanel();
  await user.click(await screen.findByRole('button', { name: 'Find the latest invoice' }));
  await waitFor(() =>
    expect(start).toHaveBeenCalledWith({
      accountId: 'account-1',
      sessionId: useAssistantStore.getState().sessionId,
      question: 'Find the latest invoice',
      openThreadId: null,
    }),
  );
  expect(screen.getByRole('log')).toHaveTextContent('Find the latest invoice');
});

it('hides New chat and the composer while the account is unavailable', async () => {
  ready({ config: { enabled: false } });
  const { onOpenAiSettings } = renderPanel();
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: 'Open AI settings' }));
  expect(onOpenAiSettings).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole('button', { name: 'New chat' })).toBeNull();
  expect(screen.queryByLabelText('Ask a question')).toBeNull();
});

it('reports an unreachable provider from the polled connection query', async () => {
  const consoleError = captureConsole('error');
  ipc.override('read_ai_configs', [config()]);
  ipc.override('read_ai_index_status', [status()]);
  ipc.override('test_ai_connection', () => {
    throw new Error('Could not connect to provider');
  });
  renderPanel();
  expect(await screen.findByText('Cannot reach the provider')).toBeInTheDocument();
  expect(consoleError).toHaveBeenCalledWith(
    'ipc test_ai_connection failed: Could not connect to provider',
  );
});

it('retries an unreachable provider from the notice without opening settings', async () => {
  const consoleError = captureConsole('error');
  const user = userEvent.setup();
  ipc.override('read_ai_configs', [config()]);
  ipc.override('read_ai_index_status', [status()]);
  const probe = vi.fn(() => {
    throw new Error('Could not connect to provider');
  });
  ipc.override('test_ai_connection', probe);
  const { onOpenAiSettings } = renderPanel();
  await user.click(await screen.findByRole('button', { name: 'Retry' }));
  await waitFor(() => expect(probe).toHaveBeenCalledTimes(INITIAL_CHECK_AND_RETRY));
  ipc.override('test_ai_connection', AVAILABLE_MODEL_COUNT);
  await user.click(await screen.findByRole('button', { name: 'Retry' }));
  expect(await screen.findByLabelText('Ask a question')).toBeInTheDocument();
  expect(screen.queryByText('Cannot reach the provider')).toBeNull();
  expect(onOpenAiSettings).not.toHaveBeenCalled();
  expect(consoleError).toHaveBeenCalledWith(
    'ipc test_ai_connection failed: Could not connect to provider',
  );
});

it('stops a running answer on the first Escape and closes the panel on the second Escape', async () => {
  const user = userEvent.setup();
  ready();
  const cancel = vi.fn(() => true);
  ipc.override('start_ai_chat', 'request-1');
  ipc.override('cancel_ai_chat', cancel);
  const { onClose } = renderPanel();
  const windowEscape = vi.fn();
  window.addEventListener('keydown', windowEscape);

  await user.click(await screen.findByRole('button', { name: 'Find the latest invoice' }));
  await waitFor(() => expect(useAssistantStore.getState().activeRequestId).toBe('request-1'));

  screen.getByLabelText('Ask a question').focus();
  await user.keyboard('{Escape}');
  expect(cancel).toHaveBeenCalledWith({ requestId: 'request-1' });
  expect(onClose).not.toHaveBeenCalled();

  await user.keyboard('{Escape}');
  expect(onClose).toHaveBeenCalledTimes(1);

  await user.click(screen.getByRole('button', { name: 'Close panel' }));
  expect(onClose).toHaveBeenCalledTimes(CLOSE_REQUESTS);
  expect(windowEscape).not.toHaveBeenCalled();
  window.removeEventListener('keydown', windowEscape);
});

it('closes only the Thinking menu on Escape and leaves the panel open', async () => {
  const user = userEvent.setup();
  ready();
  const { onClose } = renderPanel();
  const trigger = await screen.findByRole('button', { name: /^Thinking, / });

  await user.click(trigger);
  expect(await screen.findByRole('menu')).toBeInTheDocument();
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('menu')).not.toBeInTheDocument());
  expect(onClose).not.toHaveBeenCalled();

  await user.keyboard('{Escape}');
  expect(onClose).toHaveBeenCalledTimes(1);
});

it('retains model waits across panel remounts and lets Stop dismiss a forced wait', async () => {
  const user = userEvent.setup();
  ready();
  const cancel = vi.fn(() => true);
  ipc.override('start_ai_chat', 'request-1');
  ipc.override('cancel_ai_chat', cancel);
  render(<AssistantChatEvents />);
  const panel = renderPanel();
  await user.click(await screen.findByRole('button', { name: 'Find the latest invoice' }));
  await waitFor(() => expect(useAssistantStore.getState().activeRequestId).toBe('request-1'));
  const wait = {
    accountId: 'account-1',
    requestId: 'request-1',
    sessionId: useAssistantStore.getState().sessionId,
    kind: 'modelWaiting',
    round: 1,
    phase: 'model',
  } as const;
  act(() => ipc.emit('ai-chat://event', wait));
  const announcement = () =>
    screen.getByText('Waiting for the model…', { selector: '[role=status] > span' });
  const originalAnnouncement = announcement();
  act(() => ipc.emit('ai-chat://event', wait));
  expect(announcement()).toBe(originalAnnouncement);
  expect(screen.queryByTestId('assistant-caret')).toBeNull();
  panel.unmount();
  renderPanel();
  expect(await screen.findByRole('log')).toHaveTextContent('Waiting for the model…');
  const finalWait = { ...wait, phase: 'finalAnswer' } as const;
  act(() => ipc.emit('ai-chat://event', finalWait));
  act(() => ipc.emit('ai-chat://event', { ...wait, requestId: 'stale' }));
  expect(
    screen.getByText('Preparing the final answer…', { selector: '[role=status] > span' }),
  ).toBeInTheDocument();
  expect(
    screen.getByText('Preparing the final answer…', { selector: '[aria-hidden=true]' }),
  ).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Stop answering' }));
  expect(cancel).toHaveBeenCalledWith({ requestId: 'request-1' });
  expect(screen.queryByText('Preparing the final answer…')).toBeNull();
  expect(useAssistantStore.getState().messages[1]).toMatchObject({
    modelWait: null,
    outcome: 'stopped',
    text: '',
    parts: [],
  });
});

it('opens a cited email in the reading pane and touches nothing else', async () => {
  const user = userEvent.setup();
  ready();
  useSearchStore.setState({ submittedQuery: 'invoice', active: true });
  useSelectionStore.setState({
    activeAccountId: 'account-1',
    activeMailboxId: 'INBOX',
    activeThreadId: null,
  });
  renderPanel();
  await screen.findByRole('button', { name: 'New chat' });
  act(() =>
    useAssistantStore.setState({
      knownReferences: [1],
      messages: [
        {
          id: 'assistant-1',
          role: 'assistant',
          text: 'One is outstanding [1].',
          parts: [],
          outcome: 'complete',
          errorKind: null,
          errorMessage: null,
          sources: [
            {
              reference: 1,
              senderName: 'AutoCare Garage',
              senderAddress: 'billing@autocare.example',
              subject: 'Invoice #40218',
              sentAtMillis: getTime(parseISO('2026-08-11T09:12:00Z')),
              messageId: 'message-9',
              threadId: 'thread-9',
            },
          ],
          finalRound: 1,
          modelWait: null,
          streaming: false,
          createdAt: 0,
        },
      ],
    }),
  );

  await user.click(await screen.findByRole('button', { name: /AutoCare Garage/ }));

  expect(useSelectionStore.getState()).toMatchObject({
    activeThreadId: 'thread-9',
    activeMailboxId: 'INBOX',
    activeAccountId: 'account-1',
  });
  expect(useSearchStore.getState().submittedQuery).toBe('invoice');
});

it('clears the transcript on New chat', async () => {
  const user = userEvent.setup();
  ready();
  ipc.override('start_ai_chat', 'request-1');
  renderPanel();
  await user.click(await screen.findByRole('button', { name: 'Who emailed me most this month?' }));
  await waitFor(() =>
    expect(useAssistantStore.getState().messages).toHaveLength(QUESTION_AND_ANSWER),
  );
  ipc.override('cancel_ai_chat', true);
  await user.click(screen.getByRole('button', { name: 'New chat' }));
  expect(useAssistantStore.getState().messages).toHaveLength(0);
  expect(screen.getByText('Ask about your inbox')).toBeInTheDocument();
});
