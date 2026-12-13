import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import { AssistantComposer } from '@/components/ai-chat/AssistantComposer';
import type { AiChatEvent } from '@/lib/types/ipc';
import { AssistantChatEvents } from '@/lib/ai/chat-events';
import { useAssistantStore } from '@/stores/assistant';
import { ipc } from '@/tests/ipc-mock';

const WINDOW_TOKENS = 32000;
const LOW_INPUT = 8000;
const HIGH_INPUT = 28800;
const accountId = 'account-1';
const requestId = 'request-1';

beforeEach(() => {
  useAssistantStore.getState().detachAccount();
  useAssistantStore.getState().selectAccount(accountId);
  ipc.override('start_ai_chat', requestId);
});

function emitChatEvent(event: AiChatEvent) {
  act(() => ipc.emit('ai-chat://event', event));
}

function reading(inputTokens: number, estimated: boolean) {
  return {
    accountId: accountId,
    sessionId: useAssistantStore.getState().sessionId,
    requestId: requestId,
    kind: 'contextUsage' as const,
    inputTokens: inputTokens,
    contextWindowTokens: WINDOW_TOKENS,
    estimated: estimated,
  };
}

async function startRequest() {
  render(
    <>
      <AssistantChatEvents />
      <AssistantComposer />
    </>,
  );
  act(() => useAssistantStore.getState().ask('Find my invoices'));
  await waitFor(() => expect(useAssistantStore.getState().activeRequestId).toBe(requestId));
}

it('keeps a chat override across remounts, locks it during a request and resets on new chat', async () => {
  const user = userEvent.setup();
  const start = vi.fn(() => requestId);
  ipc.override('start_ai_chat', start);
  const panel = render(<AssistantComposer defaultThinking />);
  const toggle = () => screen.getByRole('switch', { name: 'Thinking' });
  expect(toggle()).toBeChecked();
  await user.click(toggle());
  panel.unmount();
  render(<AssistantComposer defaultThinking />);
  expect(toggle()).not.toBeChecked();
  act(() => useAssistantStore.getState().retry('Compare invoices'));
  await waitFor(() =>
    expect(start).toHaveBeenCalledWith(expect.objectContaining({ thinkingOverride: false })),
  );
  expect(toggle()).toBeDisabled();
  ipc.override('cancel_ai_chat', true);
  await user.click(screen.getByRole('button', { name: 'Stop answering' }));
  expect(toggle()).toBeEnabled();
  act(() => useAssistantStore.getState().newChat());
  expect(toggle()).toBeChecked();
});

it('replaces estimated context with reported usage and offers a new chat at the threshold', async () => {
  const user = userEvent.setup();
  await startRequest();
  expect(screen.getByText('Context unavailable')).toBeInTheDocument();
  emitChatEvent(reading(LOW_INPUT, true));
  expect(screen.getByText('Context ≈25% used')).toBeInTheDocument();
  expect(screen.queryByText('Near the context limit')).not.toBeInTheDocument();
  emitChatEvent(reading(HIGH_INPUT, false));
  emitChatEvent({ ...reading(LOW_INPUT, true), requestId: 'stale' });
  expect(screen.getByText('Context 90% used')).toBeInTheDocument();
  expect(screen.getByText(/Reported last input/)).toHaveTextContent(HIGH_INPUT.toLocaleString());
  ipc.override('cancel_ai_chat', true);
  await user.click(screen.getByRole('button', { name: 'Start a new chat' }));
  expect(screen.getByText('Context unavailable')).toBeInTheDocument();
});

it('retains the reading when done and discards both values on account change', async () => {
  const user = userEvent.setup();
  await startRequest();
  const usage = reading(LOW_INPUT, true);
  emitChatEvent(usage);
  emitChatEvent({
    accountId: accountId,
    requestId: requestId,
    sessionId: usage.sessionId,
    kind: 'done',
    outcome: 'complete',
    finalRound: 1,
    error: null,
  });
  await user.click(screen.getByRole('switch'));
  expect(screen.getByRole('switch')).toBeChecked();
  expect(screen.getByText('Context ≈25% used')).toBeInTheDocument();
  act(() => useAssistantStore.getState().selectAccount('account-2'));
  expect(screen.getByRole('switch')).not.toBeChecked();
  expect(screen.getByText('Context unavailable')).toBeInTheDocument();
});
