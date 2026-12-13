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

type User = ReturnType<typeof userEvent.setup>;

function thinkingTrigger() {
  return screen.getByRole('button', { name: /^Thinking, / });
}

function levelItem(label: string) {
  return screen.getByRole('menuitemradio', { name: new RegExp(`^${label}`) });
}

function overrideDot() {
  return screen.queryByTestId('thinking-override-dot');
}

async function chooseThinkingLevel(user: User, label: string) {
  await user.click(thinkingTrigger());
  await screen.findByRole('menu');
  await user.click(levelItem(label));
}

it('keeps a chat override across remounts, locks it during a request and resets on new chat', async () => {
  const user = userEvent.setup();
  const start = vi.fn(() => requestId);
  ipc.override('start_ai_chat', start);
  const panel = render(<AssistantComposer defaultThinking="medium" />);
  expect(thinkingTrigger()).toHaveAccessibleName('Thinking, Medium');
  expect(overrideDot()).not.toBeInTheDocument();
  await chooseThinkingLevel(user, 'High');
  expect(overrideDot()).toBeInTheDocument();
  panel.unmount();
  render(<AssistantComposer defaultThinking="medium" />);
  expect(thinkingTrigger()).toHaveAccessibleName('Thinking, High');
  expect(thinkingTrigger()).toHaveAccessibleDescription('Differs from account default: Medium');
  act(() => useAssistantStore.getState().retry('Compare invoices'));
  await waitFor(() =>
    expect(start).toHaveBeenCalledWith(expect.objectContaining({ thinkingOverride: 'high' })),
  );
  expect(thinkingTrigger()).toHaveAttribute('aria-disabled', 'true');
  await user.click(thinkingTrigger());
  expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  ipc.override('cancel_ai_chat', true);
  await user.click(screen.getByRole('button', { name: 'Stop answering' }));
  expect(thinkingTrigger()).toHaveAttribute('aria-disabled', 'false');
  act(() => useAssistantStore.getState().newChat());
  expect(thinkingTrigger()).toHaveAccessibleName('Thinking, Medium');
  expect(overrideDot()).not.toBeInTheDocument();
});

it('names the trigger with its level and defaults to None when the account has no level', () => {
  render(<AssistantComposer />);
  expect(thinkingTrigger()).toHaveAccessibleName('Thinking, None');
  expect(thinkingTrigger()).toHaveTextContent('ThinkingNone');
  expect(thinkingTrigger()).not.toHaveAccessibleDescription();
});

it('lists every level with its description, tags the account default and explains the scope', async () => {
  const user = userEvent.setup();
  render(<AssistantComposer defaultThinking="medium" />);
  await user.click(thinkingTrigger());
  const menu = await screen.findByRole('menu', { name: 'Thinking, Medium' });
  const levels = screen.getAllByRole('menuitemradio');
  expect(levels.map((level) => level.textContent)).toEqual([
    'NoneAnswers right away. Fastest.',
    'LowThinks briefly before answering.',
    'MediumDefaultBalances thinking and speed.',
    'HighThinks longer. Slower answers.',
    'Extra highThinks longest. Slowest answers.',
  ]);
  expect(levelItem('Medium')).toHaveAttribute('aria-checked', 'true');
  expect(menu).toHaveTextContent('For this chat only. Some models ignore this.');
  expect(screen.queryByRole('menuitem', { name: /Use account default/ })).not.toBeInTheDocument();
});

it('clears the override from the reset item or by choosing the account default again', async () => {
  const user = userEvent.setup();
  render(<AssistantComposer defaultThinking="low" />);
  await chooseThinkingLevel(user, 'Extra high');
  expect(useAssistantStore.getState().thinkingOverride).toBe('xhigh');
  await user.click(thinkingTrigger());
  await user.click(await screen.findByRole('menuitem', { name: 'Use account default (Low)' }));
  expect(useAssistantStore.getState().thinkingOverride).toBeUndefined();
  expect(thinkingTrigger()).toHaveAccessibleName('Thinking, Low');
  expect(thinkingTrigger()).toHaveFocus();

  await chooseThinkingLevel(user, 'None');
  expect(useAssistantStore.getState().thinkingOverride).toBe('none');
  await chooseThinkingLevel(user, 'Low');
  expect(useAssistantStore.getState().thinkingOverride).toBeUndefined();
  expect(overrideDot()).not.toBeInTheDocument();
});

it('opens from the keyboard, closes on Escape and lets Tab leave while answering', async () => {
  const user = userEvent.setup();
  render(<AssistantComposer defaultThinking="medium" />);
  thinkingTrigger().focus();
  await user.keyboard('{Enter}');
  expect(await screen.findByRole('menu')).toBeInTheDocument();
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('menu')).not.toBeInTheDocument());
  expect(thinkingTrigger()).toHaveFocus();

  act(() => useAssistantStore.getState().ask('Find my invoices'));
  await waitFor(() => expect(thinkingTrigger()).toHaveAttribute('aria-disabled', 'true'));
  thinkingTrigger().focus();
  await user.keyboard('{Enter}');
  expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  await user.tab();
  expect(thinkingTrigger()).not.toHaveFocus();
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
  await chooseThinkingLevel(user, 'Low');
  expect(thinkingTrigger()).toHaveAccessibleName('Thinking, Low');
  expect(screen.getByText('Context ≈25% used')).toBeInTheDocument();
  act(() => useAssistantStore.getState().selectAccount('account-2'));
  expect(thinkingTrigger()).toHaveAccessibleName('Thinking, None');
  expect(screen.getByText('Context unavailable')).toBeInTheDocument();
});
