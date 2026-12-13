import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import {
  ASSISTANT_EXAMPLES_NO_THREAD,
  ASSISTANT_EXAMPLES_WITH_ATTACHMENTS,
  ASSISTANT_EXAMPLES_WITH_THREAD,
  AssistantEmptyState,
} from '@/components/ai-chat/AssistantEmptyState';
import type { AiIndexStatus } from '@/lib/types/ipc';

const EXAMPLE_COUNT = 3;
const INDEXED_COUNT = 1234;
const TOTAL_COUNT = 5000;
const SETTINGS_CLICKS = 2;

function indexStatus(state: AiIndexStatus['state']): AiIndexStatus {
  return {
    accountId: 'account-1',
    state: state,
    indexed: INDEXED_COUNT,
    total: TOTAL_COUNT,
    indexedMessages: INDEXED_COUNT,
    totalEligibleMessages: TOTAL_COUNT,
    indexedPassages: INDEXED_COUNT,
    paused: false,
    error: null,
  };
}

it('shows new helper text, no hint when usable, and default examples when no thread is open', async () => {
  const user = userEvent.setup();
  const onSelect = vi.fn();
  render(
    <AssistantEmptyState
      indexStatus={indexStatus('complete')}
      hasOpenThread={false}
      onSelect={onSelect}
      onOpenAiSettings={vi.fn()}
    />,
  );
  expect(screen.getByText('Ask about your inbox')).toBeInTheDocument();
  expect(
    screen.getByText('The assistant searches your mail as it answers and shows each step.'),
  ).toBeInTheDocument();
  expect(screen.queryByText(/Semantic search/)).toBeNull();
  expect(screen.getAllByRole('button')).toHaveLength(EXAMPLE_COUNT);
  await user.click(screen.getByRole('button', { name: ASSISTANT_EXAMPLES_NO_THREAD[1] }));
  expect(onSelect).toHaveBeenCalledWith(ASSISTANT_EXAMPLES_NO_THREAD[1]);
});

it('switches example prompts based on open thread and attachment presence', () => {
  const { rerender } = render(
    <AssistantEmptyState
      indexStatus={indexStatus('partial')}
      hasOpenThread
      openThreadHasAttachments={false}
      onSelect={vi.fn()}
    />,
  );
  for (const prompt of ASSISTANT_EXAMPLES_WITH_THREAD) {
    expect(screen.getByRole('button', { name: prompt })).toBeInTheDocument();
  }

  rerender(
    <AssistantEmptyState
      indexStatus={indexStatus('partial')}
      hasOpenThread
      openThreadHasAttachments
      onSelect={vi.fn()}
    />,
  );
  for (const prompt of ASSISTANT_EXAMPLES_WITH_ATTACHMENTS) {
    expect(screen.getByRole('button', { name: prompt })).toBeInTheDocument();
  }
});

it('renders all three non-blocking semantic-search hint variants and routes Open AI settings', async () => {
  const user = userEvent.setup();
  const onOpenAiSettings = vi.fn();
  const { rerender } = render(
    <AssistantEmptyState
      indexStatus={indexStatus('building')}
      onSelect={vi.fn()}
      onOpenAiSettings={onOpenAiSettings}
    />,
  );
  expect(
    screen.getByText(/Semantic search is off until indexing finishes \(1,234 of 5,000 messages\)/),
  ).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Open AI settings' })).toBeNull();

  rerender(
    <AssistantEmptyState
      indexStatus={undefined}
      onSelect={vi.fn()}
      onOpenAiSettings={onOpenAiSettings}
    />,
  );
  expect(
    screen.getByText('Semantic search is off. Start the index in AI settings to turn it on.'),
  ).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open AI settings' }));
  expect(onOpenAiSettings).toHaveBeenCalledTimes(1);

  rerender(
    <AssistantEmptyState
      indexStatus={indexStatus('needsRebuild')}
      onSelect={vi.fn()}
      onOpenAiSettings={onOpenAiSettings}
    />,
  );
  expect(
    screen.getByText('Semantic search needs a rebuild. Searches use keyword search until then.'),
  ).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open AI settings' }));
  expect(onOpenAiSettings).toHaveBeenCalledTimes(SETTINGS_CLICKS);
});
