import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AiAssistantSection } from '@/components/settings/AiAssistantSection';
import type { ThinkingLevel } from '@/lib/types/ipc';
import { captureConsole } from '@/tests/console';
import { ipc } from '@/tests/ipc-mock';
import { DEFAULT_CONTEXT_WINDOW_TOKENS } from '../../ai-config-defaults';

const ACCOUNT_EMAIL = 'alex@example.com';
const LARGER_WINDOW_TOKENS = 65_536;
const LARGER_BUDGET_TOKENS = 12_000;

function renderSection(
  thinkingLevel: ThinkingLevel,
  onChanged = vi.fn(),
  thinkingBudgetTokens: number | null = null,
) {
  render(
    <AiAssistantSection
      accountId="account-1"
      accountEmail={ACCOUNT_EMAIL}
      thinkingLevel={thinkingLevel}
      thinkingBudgetTokens={thinkingBudgetTokens}
      contextWindowTokens={DEFAULT_CONTEXT_WINDOW_TOKENS}
      onChanged={onChanged}
    />,
  );
  return onChanged;
}

it('saves the chosen Thinking level immediately and shows an inline error on failure', async () => {
  const user = userEvent.setup();
  const saveThinking = vi.fn();
  ipc.override('set_ai_thinking', saveThinking);
  const onChanged = renderSection('none');

  const trigger = screen.getByRole('combobox', { name: `Thinking for ${ACCOUNT_EMAIL}` });
  expect(trigger).toHaveTextContent('None');
  await user.click(trigger);
  const levels = await screen.findAllByRole('option');
  expect(levels.map((option) => option.textContent)).toEqual([
    'None',
    'Low',
    'Medium',
    'High',
    'Extra high',
  ]);
  await user.click(screen.getByRole('option', { name: 'High' }));
  await waitFor(() =>
    expect(saveThinking).toHaveBeenCalledWith({ accountId: 'account-1', level: 'high' }),
  );
  expect(onChanged).toHaveBeenCalledTimes(1);

  const consoleError = captureConsole('error');
  ipc.override('set_ai_thinking', () => {
    throw new Error('Could not save thinking');
  });
  await user.click(trigger);
  await user.click(await screen.findByRole('option', { name: 'Low' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not save thinking');
  expect(consoleError).toHaveBeenCalledWith('ipc set_ai_thinking failed: Could not save thinking');
});

it('saves a typed Context window with the Save button and shows Rust range errors inline', async () => {
  const user = userEvent.setup();
  const saveWindow = vi.fn();
  ipc.override('set_ai_context_window', saveWindow);
  const onChanged = renderSection('medium');

  const field = screen.getByRole('textbox', { name: `Context window for ${ACCOUNT_EMAIL}` });
  expect(field).toHaveValue(String(DEFAULT_CONTEXT_WINDOW_TOKENS));
  expect(field).toHaveAttribute('inputmode', 'numeric');
  await user.clear(field);
  await user.type(field, String(LARGER_WINDOW_TOKENS));
  const saveButtons = screen.getAllByRole('button', { name: 'Save' });
  await user.click(saveButtons[1]);
  await waitFor(() =>
    expect(saveWindow).toHaveBeenCalledWith({
      accountId: 'account-1',
      tokens: LARGER_WINDOW_TOKENS,
    }),
  );
  expect(onChanged).toHaveBeenCalledTimes(1);

  const consoleError = captureConsole('error');
  ipc.override('set_ai_context_window', () => {
    throw new Error('Context window must be between 16384 and 1048576 tokens');
  });
  await user.clear(field);
  await user.type(field, '1000{Enter}');
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Context window must be between 16384 and 1048576 tokens',
  );
  expect(consoleError).toHaveBeenCalledWith(
    'ipc set_ai_context_window failed: Context window must be between 16384 and 1048576 tokens',
  );
});

it('saves a typed Thinking budget on Enter and clears a previous error once it succeeds', async () => {
  const user = userEvent.setup();
  const saveBudget = vi.fn();
  ipc.override('set_ai_thinking_budget', saveBudget);
  const onChanged = renderSection('high');

  const field = screen.getByRole('textbox', { name: `Thinking budget for ${ACCOUNT_EMAIL}` });
  expect(field).toHaveValue('');
  expect(field).toHaveAttribute('placeholder', 'Level default');
  await user.type(field, '12k{Enter}');
  expect(await screen.findByRole('alert')).toHaveTextContent('Enter a whole number of tokens.');
  expect(saveBudget).not.toHaveBeenCalled();

  await user.clear(field);
  await user.type(field, ` ${LARGER_BUDGET_TOKENS} {Enter}`);
  await waitFor(() =>
    expect(saveBudget).toHaveBeenCalledWith({
      accountId: 'account-1',
      tokens: LARGER_BUDGET_TOKENS,
    }),
  );
  expect(onChanged).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});

it('shows a saved Thinking budget and clears it back to the level default when emptied', async () => {
  const user = userEvent.setup();
  const saveBudget = vi.fn();
  ipc.override('set_ai_thinking_budget', saveBudget);
  const onChanged = renderSection('medium', vi.fn(), LARGER_BUDGET_TOKENS);

  const field = screen.getByRole('textbox', { name: `Thinking budget for ${ACCOUNT_EMAIL}` });
  expect(field).toHaveValue(String(LARGER_BUDGET_TOKENS));
  await user.clear(field);
  await user.type(field, '   {Enter}');
  await waitFor(() =>
    expect(saveBudget).toHaveBeenCalledWith({ accountId: 'account-1', tokens: null }),
  );
  expect(onChanged).toHaveBeenCalledTimes(1);
});

it('falls back to a generic message when saving the Thinking budget fails without a reason', async () => {
  const user = userEvent.setup();
  const consoleError = captureConsole('error');
  ipc.override('set_ai_thinking_budget', () => {
    throw new Error('');
  });
  renderSection('low');

  await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  expect(await screen.findByRole('alert')).toHaveTextContent("Couldn't save thinking budget.");
  expect(consoleError).toHaveBeenCalled();
});
