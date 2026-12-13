import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { getTime, secondsToMilliseconds, subSeconds } from 'date-fns';
import { afterEach, expect, it, vi } from 'vitest';
import { AssistantCompactionMarker } from '@/components/ai-chat/parts/AssistantCompactionMarker';
import type { AssistantCompactionPart } from '@/stores/assistant/parts';

const FOURTEEN = 14;
const TWO_SECONDS = 2;

function compactionPart(overrides: Partial<AssistantCompactionPart> = {}): AssistantCompactionPart {
  return {
    kind: 'compaction',
    partId: 'cmp-1',
    scope: 'earlierQuestions',
    round: null,
    status: 'summarised',
    startedAtMillis: getTime(new Date()),
    messagesBefore: FOURTEEN,
    messagesAfter: 1,
    summary: 'Earlier bills summarised [8].',
    foldsEarlierSummary: false,
    ...overrides,
  };
}

afterEach(() => {
  vi.useRealTimers();
});

it('shows elapsed time after 1 second while running', () => {
  vi.useFakeTimers();
  const start = subSeconds(new Date(), TWO_SECONDS);
  render(
    <AssistantCompactionMarker
      part={compactionPart({ status: 'running', startedAtMillis: getTime(start), summary: null })}
      disclosureKey="k"
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByText('Summarising earlier messages…')).toBeInTheDocument();
  expect(screen.getByText('2 s')).toBeInTheDocument();
  act(() => {
    vi.advanceTimersByTime(secondsToMilliseconds(1));
  });
  expect(screen.getByText('3 s')).toBeInTheDocument();
});

it('renders summarised count and toggles the plain-text summary', async () => {
  const user = userEvent.setup();
  const onToggle = vi.fn();
  const { rerender } = render(
    <AssistantCompactionMarker
      part={compactionPart()}
      disclosureKey="msg:compaction:cmp-1"
      expandedOverride={undefined}
      onToggle={onToggle}
    />,
  );
  expect(screen.getByText('Earlier messages summarised')).toBeInTheDocument();
  expect(screen.getByText('14 → 1')).toBeInTheDocument();
  const toggle = screen.getByRole('button', { name: 'View summary' });
  expect(toggle).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByText('Earlier bills summarised [8].')).toBeNull();

  await user.click(toggle);
  expect(onToggle).toHaveBeenCalledWith('msg:compaction:cmp-1', false);

  rerender(
    <AssistantCompactionMarker
      part={compactionPart()}
      disclosureKey="msg:compaction:cmp-1"
      expandedOverride={true}
      onToggle={onToggle}
    />,
  );
  expect(screen.getByText('Earlier bills summarised [8].')).toBeInTheDocument();
});

it('renders fallback warning and failed alert states', () => {
  const { rerender } = render(
    <AssistantCompactionMarker
      part={compactionPart({ status: 'fallback', summary: null })}
      disclosureKey="k"
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByText('Shortened without a summary')).toBeInTheDocument();
  expect(
    screen.getByText(
      'Older tool results were cut to one line and the oldest exchanges were dropped.',
    ),
  ).toBeInTheDocument();

  rerender(
    <AssistantCompactionMarker
      part={compactionPart({ status: 'failed', summary: null })}
      disclosureKey="k"
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent(
    "This conversation is too long for the model's context window.",
  );
});
