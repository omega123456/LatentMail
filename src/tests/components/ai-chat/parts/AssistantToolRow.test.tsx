import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { secondsToMilliseconds } from 'date-fns';
import { expect, it, vi } from 'vitest';
import { AssistantToolRow } from '@/components/ai-chat/parts/AssistantToolRow';
import type { AssistantToolCallPart } from '@/stores/assistant/parts';

const FOURTEEN_RESULTS = 14;
const ELEVEN_MORE = 11;
const DURATION_SECONDS = 2;
const SECOND_PAGE_OFFSET = 10;
const LONG_QUERY_REPEATS = 12;

function toolPart(overrides: Partial<AssistantToolCallPart> = {}): AssistantToolCallPart {
  return {
    kind: 'toolCall',
    callId: 'call-1',
    round: 1,
    callsInRound: 1,
    tool: 'search_messages',
    target: 'from:billing@northgrid.co.uk',
    input: { query: 'from:billing@northgrid.co.uk' },
    status: 'done',
    count: FOURTEEN_RESULTS,
    preview: ['[8] Northgrid Energy · Your November bill'],
    moreCount: ELEVEN_MORE,
    error: null,
    durationMillis: secondsToMilliseconds(DURATION_SECONDS),
    catalogue: null,
    firstRun: false,
    ...overrides,
  };
}

it('renders verb, code query target, count, duration, and expands plain-text detail on click', async () => {
  const user = userEvent.setup();
  const onToggle = vi.fn();
  const { rerender } = render(
    <AssistantToolRow
      part={toolPart()}
      disclosureKey="msg:call:call-1"
      expandedOverride={undefined}
      onToggle={onToggle}
    />,
  );
  const button = screen.getByRole('button', { name: /Searched mail/ });
  expect(button).toHaveAttribute('aria-expanded', 'false');
  expect(button).toHaveTextContent('from:billing@northgrid.co.uk');
  expect(button).toHaveTextContent('14 results');
  expect(button).toHaveTextContent('2 s');

  await user.click(button);
  expect(onToggle).toHaveBeenCalledWith('msg:call:call-1', false);

  rerender(
    <AssistantToolRow
      part={toolPart()}
      disclosureKey="msg:call:call-1"
      expandedOverride={true}
      onToggle={onToggle}
    />,
  );
  expect(screen.getByText('[8] Northgrid Energy · Your November bill')).toBeInTheDocument();
  expect(screen.getByText('+11 more')).toBeInTheDocument();
});

it('expands failed rows by default with plain-text error detail and error styling', () => {
  render(
    <AssistantToolRow
      part={toolPart({
        tool: 'read_attachment',
        target: 'scan-0412.jpg',
        status: 'failed',
        count: null,
        error: 'This file is an image.',
      })}
      disclosureKey="msg:call:call-fail"
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  const button = screen.getByRole('button', { name: /Couldn't read attachment/ });
  expect(button).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByText('This file is an image.')).toBeInTheDocument();
});

it('formats semantic search filter target and running/stopped/notFinished states', () => {
  const { rerender } = render(
    <AssistantToolRow
      part={toolPart({
        tool: 'semantic_search',
        target: 'price increase · from:hartley',
        status: 'running',
        durationMillis: null,
      })}
      disclosureKey="k"
      expandedOverride={false}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByRole('button')).toHaveTextContent('Searching by meaning…');
  expect(screen.getByText('from:hartley').tagName).toBe('CODE');

  rerender(
    <AssistantToolRow
      part={toolPart({
        tool: 'mailbox_overview',
        target: null,
        status: 'stopped',
        input: {},
        preview: [],
      })}
      disclosureKey="k"
      expandedOverride={true}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByRole('button')).toHaveTextContent('Stopped');

  rerender(
    <AssistantToolRow
      part={toolPart({ status: 'notFinished', input: { limit: 10 } })}
      disclosureKey="k"
      expandedOverride={true}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByRole('button')).toHaveTextContent('Not finished');
  expect(screen.getByText('10')).toBeInTheDocument();
});

it('keeps the sort and offset label outside the truncating search target', () => {
  const longQuery = `${'drive health check report '.repeat(LONG_QUERY_REPEATS)}-"no preview"`;
  render(
    <AssistantToolRow
      part={toolPart({
        target: longQuery,
        input: { query: longQuery, sort: 'oldest', offset: SECOND_PAGE_OFFSET },
      })}
      disclosureKey="msg:call:call-1"
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  const qualifier = screen.getByText('oldest first · from #11');
  const target = screen.getByText(longQuery);
  expect(qualifier).toHaveClass('shrink-0');
  expect(target.closest('.truncate')).not.toContainElement(qualifier);
  expect(screen.getByRole('button', { name: /Searched mail/ })).toContainElement(qualifier);
});
