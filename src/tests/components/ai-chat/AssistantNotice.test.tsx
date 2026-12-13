import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AssistantNotice } from '@/components/ai-chat/AssistantNotice';
import type {
  AssistantUnavailableCause,
  ConnectionRetry,
} from '@/components/ai-chat/AssistantNotice';

function idleConnection(): ConnectionRetry {
  return { retrying: false, retry: vi.fn() };
}

function renderNotice(
  cause: AssistantUnavailableCause,
  connection = idleConnection(),
  onOpenSettings = vi.fn(),
) {
  return {
    connection,
    onOpenSettings,
    ...render(
      <AssistantNotice
        cause={cause}
        accountEmail="alex@example.com"
        endpoint="https://api.example.com/v1"
        connection={connection}
        onOpenSettings={onOpenSettings}
      />,
    ),
  };
}

it('names the account when AI is turned off', async () => {
  const user = userEvent.setup();
  const { onOpenSettings } = renderNotice('disabled');
  expect(screen.getByText('AI is turned off for this account')).toBeInTheDocument();
  expect(screen.getByText(/alex@example.com/)).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open AI settings' }));
  expect(onOpenSettings).toHaveBeenCalledTimes(1);
});

it('asks for an API root', () => {
  renderNotice('noApiRoot');
  expect(screen.getByText('No API root saved')).toBeInTheDocument();
});

it('asks for a chat model', () => {
  renderNotice('noChatModel');
  expect(screen.getByText('No chat model selected')).toBeInTheDocument();
});

it('names the unreachable host, takes the error accent and retries in place', async () => {
  const user = userEvent.setup();
  const { container, connection, onOpenSettings } = renderNotice('unreachable');
  expect(screen.getByText('Cannot reach the provider')).toBeInTheDocument();
  expect(screen.getByText(/api\.example\.com/)).toBeInTheDocument();
  expect(container.querySelector('span[aria-hidden="true"]')).toHaveClass('bg-error');
  await user.click(screen.getByRole('button', { name: 'Retry' }));
  expect(connection.retry).toHaveBeenCalledTimes(1);
  expect(onOpenSettings).not.toHaveBeenCalled();
});

it('disables the retry while a check is already running', () => {
  renderNotice('unreachable', { retrying: true, retry: vi.fn() });
  expect(screen.getByRole('button', { name: 'Retrying…' })).toBeDisabled();
});

it('falls back to plain wording when there is no usable endpoint', () => {
  const { rerender } = render(
    <AssistantNotice
      cause="unreachable"
      accountEmail="alex@example.com"
      endpoint={null}
      connection={idleConnection()}
      onOpenSettings={vi.fn()}
    />,
  );
  expect(screen.getByText(/the provider failed/)).toBeInTheDocument();
  rerender(
    <AssistantNotice
      cause="unreachable"
      accountEmail="alex@example.com"
      endpoint="not a url"
      connection={idleConnection()}
      onOpenSettings={vi.fn()}
    />,
  );
  expect(screen.getByText(/not a url failed/)).toBeInTheDocument();
});
