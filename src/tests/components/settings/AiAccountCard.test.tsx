import { screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { AiAccountCard } from '@/components/settings/AiAccountCard';
import { renderWithQueryClient } from '@/tests/render-with-query-client';

const DEFAULT_CONTEXT_WINDOW_TOKENS = 32_768;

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
        chatModel: null,
        embeddingModel: null,
        embeddingDimensions: null,
        hasApiKey: false,
        indexPaused: false,
        thinkingEnabled: false,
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

it('places the Assistant subsection between Models and Index when AI is enabled', () => {
  const { container } = renderWithQueryClient(
    <AiAccountCard
      expanded
      config={{
        accountId: 'account',
        email: 'person@example.com',
        displayName: 'Person',
        enabled: true,
        baseUrl: 'http://localhost:11434/v1',
        chatModel: 'qwen3-14b',
        embeddingModel: 'nomic-embed-text',
        embeddingDimensions: 768,
        hasApiKey: false,
        indexPaused: false,
        thinkingEnabled: true,
        contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
      }}
      onToggle={() => undefined}
      onChanged={() => undefined}
    />,
  );
  const headings = Array.from(container.querySelectorAll('h3')).map((node) => node.textContent);
  expect(headings).toEqual(['Connection', 'Models', 'Assistant', 'Index']);
});
