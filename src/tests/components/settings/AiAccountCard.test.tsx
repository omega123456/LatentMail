import { screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { AiAccountCard } from '@/components/settings/AiAccountCard';
import { renderWithQueryClient } from '@/tests/render-with-query-client';
import { DEFAULT_CONTEXT_WINDOW_TOKENS } from '../../ai-config-defaults';

it('keeps disabled account configuration hidden', () => {
  renderWithQueryClient(
    <AiAccountCard
      expanded
      config={{
        accountId: 'account',
        email: 'person@example.com',
        displayName: 'Person',
        enabled: false,
        baseUrl: null,
        embeddingBaseUrl: null,
        chatModel: null,
        embeddingModel: null,
        embeddingDimensions: null,
        hasApiKey: false,
        hasEmbeddingApiKey: false,
        indexPaused: false,
        thinkingLevel: 'none',
        thinkingBudgetTokens: null,
        contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
      }}
      onToggle={() => undefined}
      onChanged={() => undefined}
    />,
  );
  expect(screen.getByText('Off')).toBeTruthy();
  expect(screen.queryByText('Connection')).toBeNull();
  expect(screen.queryByText('Assistant')).toBeNull();
});

it('places the embedding endpoint after Connection and Assistant between Models and Index', () => {
  const { container } = renderWithQueryClient(
    <AiAccountCard
      expanded
      config={{
        accountId: 'account',
        email: 'person@example.com',
        displayName: 'Person',
        enabled: true,
        baseUrl: 'http://localhost:11434/v1',
        embeddingBaseUrl: null,
        chatModel: 'qwen3-14b',
        embeddingModel: 'nomic-embed-text',
        embeddingDimensions: 768,
        hasApiKey: false,
        hasEmbeddingApiKey: false,
        indexPaused: false,
        thinkingLevel: 'medium',
        thinkingBudgetTokens: null,
        contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
      }}
      onToggle={() => undefined}
      onChanged={() => undefined}
    />,
  );
  const headings = Array.from(container.querySelectorAll('h3')).map((node) => node.textContent);
  expect(headings).toEqual([
    'Connection',
    'Embedding endpoint',
    'Models',
    'Chat model',
    'Embedding model',
    'Assistant',
    'Index',
  ]);
});
