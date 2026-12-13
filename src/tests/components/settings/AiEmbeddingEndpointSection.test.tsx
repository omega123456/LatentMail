import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AiEmbeddingEndpointSection } from '@/components/settings/AiEmbeddingEndpointSection';
import { ipc } from '@/tests/ipc-mock';
import { renderWithQueryClient } from '@/tests/render-with-query-client';
import { captureConsole } from '@/tests/console';

const EMBEDDING_MODEL_COUNT = 3;
const EMBEDDING_URL = 'http://192.168.1.20:1234/v1/';
const SWITCH_LABEL = 'Use a separate embedding endpoint for ada@example.com';

type SectionOverrides = {
  embeddingBaseUrl?: string | null;
  hasEmbeddingApiKey?: boolean;
  onChanged?: () => void;
};

function renderSection(overrides: SectionOverrides = {}) {
  return renderWithQueryClient(
    <AiEmbeddingEndpointSection
      accountId="account"
      accountEmail="ada@example.com"
      embeddingBaseUrl={overrides.embeddingBaseUrl ?? null}
      hasEmbeddingApiKey={overrides.hasEmbeddingApiKey ?? false}
      onChanged={overrides.onChanged ?? (() => undefined)}
    />,
  );
}

it('is off by default and does not poll an endpoint that is not set', () => {
  const probe = vi.fn(() => EMBEDDING_MODEL_COUNT);
  ipc.override('test_ai_connection', probe);
  renderSection();
  expect(screen.getByRole('switch', { name: SWITCH_LABEL })).not.toBeChecked();
  expect(screen.queryByLabelText('Embedding endpoint URL')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Test connection' })).toBeNull();
  expect(probe).not.toHaveBeenCalled();
});

it('saves a separate embedding URL against the embedding endpoint', async () => {
  const user = userEvent.setup();
  const save = vi.fn();
  const onChanged = vi.fn();
  ipc.override('set_ai_base_url', (request) => {
    save(request);
  });
  renderSection({ onChanged: onChanged });
  await user.click(screen.getByRole('switch', { name: SWITCH_LABEL }));
  await user.type(screen.getByLabelText('Embedding endpoint URL'), `${EMBEDDING_URL}{Enter}`);
  expect(save).toHaveBeenCalledWith({
    accountId: 'account',
    endpoint: 'embedding',
    baseUrl: EMBEDDING_URL,
  });
  expect(onChanged).toHaveBeenCalled();
});

it('shows why a separate embedding URL was rejected', async () => {
  const consoleError = captureConsole('error');
  const user = userEvent.setup();
  ipc.override('set_ai_base_url', () => {
    throw new Error('API root must use http or https');
  });
  renderSection();
  await user.click(screen.getByRole('switch', { name: SWITCH_LABEL }));
  await user.type(screen.getByLabelText('Embedding endpoint URL'), 'ftp://host{Enter}');
  expect(await screen.findByRole('alert')).toHaveTextContent('API root must use http or https');
  expect(consoleError).toHaveBeenCalledWith(
    'ipc set_ai_base_url failed: API root must use http or https',
  );
});

it('turns an unsaved override back off without asking', async () => {
  const user = userEvent.setup();
  renderSection();
  const toggle = screen.getByRole('switch', { name: SWITCH_LABEL });
  await user.click(toggle);
  await user.click(toggle);
  expect(screen.queryByLabelText('Embedding endpoint URL')).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
});

it('polls a saved override through the embedding endpoint', async () => {
  const probe = vi.fn(() => EMBEDDING_MODEL_COUNT);
  ipc.override('test_ai_connection', probe);
  renderSection({ embeddingBaseUrl: EMBEDDING_URL, hasEmbeddingApiKey: true });
  expect(screen.getByRole('switch', { name: SWITCH_LABEL })).toBeChecked();
  expect(screen.getByLabelText('Embedding endpoint URL')).toHaveValue(EMBEDDING_URL);
  expect(await screen.findByText('3 models available')).toBeInTheDocument();
  expect(probe).toHaveBeenCalledWith({ accountId: 'account', endpoint: 'embedding' });
});

it('asks before removing a saved override and keeps it on cancel', async () => {
  const user = userEvent.setup();
  const clear = vi.fn();
  ipc.override('clear_ai_embedding_endpoint', () => {
    clear();
  });
  renderSection({ hasEmbeddingApiKey: true });
  await user.click(screen.getByRole('switch', { name: SWITCH_LABEL }));
  const confirm = screen.getByRole('alert');
  expect(confirm).toHaveTextContent('Use the shared endpoint for embeddings?');
  await user.click(within(confirm).getByRole('button', { name: 'Cancel' }));
  expect(clear).not.toHaveBeenCalled();
  expect(screen.getByRole('switch', { name: SWITCH_LABEL })).toBeChecked();
});

it('removes a saved override and its key once confirmed', async () => {
  const user = userEvent.setup();
  const clear = vi.fn();
  const onChanged = vi.fn();
  ipc.override('clear_ai_embedding_endpoint', (request) => {
    clear(request);
  });
  renderSection({ embeddingBaseUrl: EMBEDDING_URL, onChanged: onChanged });
  await user.click(screen.getByRole('switch', { name: SWITCH_LABEL }));
  await user.click(screen.getByRole('button', { name: 'Remove' }));
  expect(clear).toHaveBeenCalledWith({ accountId: 'account' });
  expect(onChanged).toHaveBeenCalled();
  expect(screen.getByRole('switch', { name: SWITCH_LABEL })).not.toBeChecked();
  expect(screen.queryByLabelText('Embedding endpoint URL')).toBeNull();
});

it('keeps the override on when removing it fails', async () => {
  const consoleError = captureConsole('error');
  const user = userEvent.setup();
  ipc.override('clear_ai_embedding_endpoint', () => {
    throw new Error('Keychain unavailable');
  });
  renderSection({ hasEmbeddingApiKey: true });
  await user.click(screen.getByRole('switch', { name: SWITCH_LABEL }));
  await user.click(screen.getByRole('button', { name: 'Remove' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Keychain unavailable');
  expect(screen.getByRole('switch', { name: SWITCH_LABEL })).toBeChecked();
  expect(consoleError).toHaveBeenCalledWith(
    'ipc clear_ai_embedding_endpoint failed: Keychain unavailable',
  );
});
