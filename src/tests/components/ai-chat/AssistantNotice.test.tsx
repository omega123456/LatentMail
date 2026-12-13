import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AssistantNotice } from '@/components/ai-chat/AssistantNotice';
import type { AssistantUnavailableCause } from '@/components/ai-chat/AssistantNotice';

function renderNotice(cause: AssistantUnavailableCause, onAction = vi.fn()) {
  return {
    onAction,
    ...render(
      <AssistantNotice
        cause={cause}
        accountEmail="alex@example.com"
        endpoint="https://api.example.com/v1"
        onAction={onAction}
      />,
    ),
  };
}

it('names the account when AI is turned off', async () => {
  const user = userEvent.setup();
  const { onAction } = renderNotice('disabled');
  expect(screen.getByText('AI is turned off for this account')).toBeInTheDocument();
  expect(screen.getByText(/alex@example.com/)).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open AI settings' }));
  expect(onAction).toHaveBeenCalledWith('disabled');
});

it('asks for an API root', () => {
  renderNotice('noApiRoot');
  expect(screen.getByText('No API root saved')).toBeInTheDocument();
});

it('asks for a chat model', () => {
  renderNotice('noChatModel');
  expect(screen.getByText('No chat model selected')).toBeInTheDocument();
});

it('names the unreachable host and takes the error accent', () => {
  const { container } = renderNotice('unreachable');
  expect(screen.getByText('Cannot reach the provider')).toBeInTheDocument();
  expect(screen.getByText(/api\.example\.com/)).toBeInTheDocument();
  expect(container.querySelector('span[aria-hidden="true"]')).toHaveClass('bg-error');
  expect(screen.getByRole('button', { name: 'Test the connection' })).toBeInTheDocument();
});

it('falls back to plain wording when there is no usable endpoint', () => {
  const { rerender } = render(
    <AssistantNotice
      cause="unreachable"
      accountEmail="alex@example.com"
      endpoint={null}
      onAction={vi.fn()}
    />,
  );
  expect(screen.getByText(/the provider failed/)).toBeInTheDocument();
  rerender(
    <AssistantNotice
      cause="unreachable"
      accountEmail="alex@example.com"
      endpoint="not a url"
      onAction={vi.fn()}
    />,
  );
  expect(screen.getByText(/not a url failed/)).toBeInTheDocument();
});
