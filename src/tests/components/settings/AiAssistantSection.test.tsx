import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import {
  AiAssistantSection,
  contextWindowOptionsFor,
} from '@/components/settings/AiAssistantSection';
import { captureConsole } from '@/tests/console';
import { ipc } from '@/tests/ipc-mock';

const DEFAULT_TOKENS = 32_768;
const CUSTOM_TOKENS = 49_152;
const PRESET_COUNT = 5;

it('includes preset options and appends a stored non-preset context window value in order', () => {
  expect(contextWindowOptionsFor(DEFAULT_TOKENS)).toHaveLength(PRESET_COUNT);
  const withCustom = contextWindowOptionsFor(CUSTOM_TOKENS);
  expect(withCustom).toHaveLength(PRESET_COUNT + 1);
  expect(withCustom.map((option) => option.value)).toContain(String(CUSTOM_TOKENS));
});

it('saves Thinking immediately and shows an inline error on failure', async () => {
  const user = userEvent.setup();
  const saveThinking = vi.fn();
  const onChanged = vi.fn();
  ipc.override('set_ai_thinking', saveThinking);

  render(
    <AiAssistantSection
      accountId="account-1"
      accountEmail="alex@example.com"
      thinkingEnabled={false}
      contextWindowTokens={DEFAULT_TOKENS}
      onChanged={onChanged}
    />,
  );

  const toggle = screen.getByRole('switch', { name: 'Thinking for alex@example.com' });
  await user.click(toggle);
  await waitFor(() =>
    expect(saveThinking).toHaveBeenCalledWith({ accountId: 'account-1', enabled: true }),
  );
  expect(onChanged).toHaveBeenCalledTimes(1);

  const consoleError = captureConsole('error');
  ipc.override('set_ai_thinking', () => {
    throw new Error('Could not save thinking');
  });
  await user.click(toggle);
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not save thinking');
  expect(consoleError).toHaveBeenCalledWith('ipc set_ai_thinking failed: Could not save thinking');
});

it('saves Context window immediately and shows an inline error on failure', async () => {
  const user = userEvent.setup();
  const saveWindow = vi.fn();
  const onChanged = vi.fn();
  ipc.override('set_ai_context_window', saveWindow);

  render(
    <AiAssistantSection
      accountId="account-1"
      accountEmail="alex@example.com"
      thinkingEnabled={true}
      contextWindowTokens={DEFAULT_TOKENS}
      onChanged={onChanged}
    />,
  );

  const trigger = screen.getByRole('combobox', { name: 'Context window for alex@example.com' });
  await user.click(trigger);
  await user.click(await screen.findByRole('option', { name: '64K tokens' }));
  await waitFor(() =>
    expect(saveWindow).toHaveBeenCalledWith({ accountId: 'account-1', tokens: 65_536 }),
  );
  expect(onChanged).toHaveBeenCalledTimes(1);

  const consoleError = captureConsole('error');
  ipc.override('set_ai_context_window', () => {
    throw new Error('Out of range');
  });
  await user.click(trigger);
  await user.click(await screen.findByRole('option', { name: '16K tokens' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Out of range');
  expect(consoleError).toHaveBeenCalledWith('ipc set_ai_context_window failed: Out of range');
});
