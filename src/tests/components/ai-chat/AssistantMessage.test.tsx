import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { getTime, parseISO, secondsToMilliseconds } from 'date-fns';
import { expect, it, vi } from 'vitest';
import { AssistantMessage } from '@/components/ai-chat/AssistantMessage';
import type { AssistantMessage as AssistantMessageModel } from '@/stores/assistant';

const REF_FIVE = 5;
const REF_EIGHT = 8;
const TOOL_MS = 200;
const THREE_SECONDS = 3;
const COMPACTION_BEFORE = 14;

const message = (overrides: Partial<AssistantMessageModel> = {}): AssistantMessageModel => ({
  id: 'assistant-1',
  role: 'assistant',
  text: 'The deadline is **Friday** [5].',
  parts: [],
  outcome: 'complete',
  errorKind: null,
  errorMessage: null,
  sources: [],
  finalRound: 1,
  modelWait: null,
  streaming: false,
  createdAt: 0,
  ...overrides,
});

it('renders a question as plain text in its own bubble', () => {
  render(
    <AssistantMessage
      message={message({ role: 'user', text: 'What is **not** markdown here?' })}
      onSourceActivate={vi.fn()}
    />,
  );
  expect(screen.getByText('What is **not** markdown here?')).toBeInTheDocument();
  expect(screen.getByText('You')).toBeInTheDocument();
});

const multiPartSources = [
  {
    reference: REF_EIGHT,
    senderName: 'Northgrid Energy',
    senderAddress: 'billing@northgrid.co.uk',
    subject: 'November bill',
    sentAtMillis: getTime(parseISO('2026-08-11T09:12:00Z')),
    messageId: 'message-8',
    threadId: 'thread-8',
  },
  {
    reference: REF_FIVE,
    senderName: 'Northgrid Energy',
    senderAddress: 'billing@northgrid.co.uk',
    subject: 'October bill',
    sentAtMillis: getTime(parseISO('2026-07-11T09:12:00Z')),
    messageId: 'message-5',
    threadId: 'thread-5',
  },
];

const multiPartParts: AssistantMessageModel['parts'] = [
  {
    kind: 'toolCall',
    callId: 'c0',
    round: 0,
    callsInRound: 1,
    tool: 'list_tools',
    target: null,
    input: {},
    status: 'done',
    count: 1,
    preview: [],
    moreCount: 0,
    error: null,
    durationMillis: TOOL_MS,
    catalogue: { toolNames: ['search_messages'], added: [], removed: [], firstRun: true },
    firstRun: true,
  },
  {
    kind: 'thinking',
    partId: 'th-1',
    round: 1,
    text: 'Plan search',
    finished: true,
    durationMillis: secondsToMilliseconds(THREE_SECONDS),
    returned: true,
  },
  {
    kind: 'toolCall',
    callId: 'c1',
    round: 1,
    callsInRound: 1,
    tool: 'search_messages',
    target: 'bill',
    input: { query: 'bill' },
    status: 'done',
    count: 1,
    preview: [],
    moreCount: 0,
    error: null,
    durationMillis: TOOL_MS,
    catalogue: null,
    firstRun: false,
  },
  { kind: 'text', partId: 'tx-interim', round: 1, text: 'Checking bills now.' },
  {
    kind: 'compaction',
    partId: 'cmp-mid',
    scope: 'currentQuestion',
    round: 1,
    status: 'summarised',
    startedAtMillis: 0,
    messagesBefore: COMPACTION_BEFORE,
    messagesAfter: 1,
    summary: 'Summary',
    foldsEarlierSummary: false,
  },
  { kind: 'text', partId: 'tx-final', round: 2, text: 'Final answer [8] and unknown [99].' },
];

function multiPartMessage(): AssistantMessageModel {
  return message({
    outcome: 'roundLimit',
    text: 'Final answer [8] and unknown [99].',
    parts: multiPartParts,
    sources: multiPartSources,
  });
}

it('renders parts in arrival order, mutes interim text on completion, and orders final answer -> terminal -> sources', () => {
  const { container } = render(
    <AssistantMessage
      knownReferences={new Set([REF_FIVE, REF_EIGHT])}
      message={multiPartMessage()}
      onSourceActivate={vi.fn()}
    />,
  );

  expect(screen.getByRole('button', { name: /Loaded 1 tool/ })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Thought for 3 s' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: /1 tool call/ })).toBeInTheDocument();
  expect(screen.getByText('Checking bills now.')).toHaveClass('text-on-surface-variant');
  expect(screen.getByText('Earlier messages summarised')).toBeInTheDocument();
  expect(container.querySelectorAll('cite')).toHaveLength(1);
  expect(container.querySelector('cite')).toHaveTextContent('[8]');
  expect(
    screen.getByText('Stopped after 25 steps. Ask a narrower question to continue.'),
  ).toBeInTheDocument();
  expect(screen.getByText('Sources · 2')).toBeInTheDocument();
});

it('keeps stalled answers and sources available without copying the stop notice', async () => {
  const user = userEvent.setup();
  const writeText = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined);
  const answer = multiPartMessage();
  render(
    <AssistantMessage
      message={{ ...answer, outcome: 'searchStalled' }}
      onSourceActivate={vi.fn()}
    />,
  );
  expect(screen.getByText('Answer ready, 2 sources')).toBeInTheDocument();
  expect(screen.getByText('Sources · 2')).toBeInTheDocument();
  expect(
    screen.getByText(
      'Repeated searches found no new messages. The answer uses the results so far.',
    ),
  ).toBeInTheDocument();
  expect(screen.queryByText(/Stopped after 25 steps/)).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Copy message' }));
  expect(writeText).toHaveBeenCalledWith(answer.text);
  expect(await screen.findByText('Copied message')).toBeInTheDocument();
});

it('suppresses a duplicate terminal alert when compaction already failed with contextExceeded', () => {
  render(
    <AssistantMessage
      message={message({
        outcome: 'failed',
        errorKind: 'contextExceeded',
        text: '',
        parts: [
          {
            kind: 'compaction',
            partId: 'cmp-fail',
            scope: 'currentQuestion',
            round: 1,
            status: 'failed',
            startedAtMillis: 0,
            messagesBefore: COMPACTION_BEFORE,
            messagesAfter: COMPACTION_BEFORE,
            summary: null,
            foldsEarlierSummary: false,
          },
        ],
      })}
      onSourceActivate={vi.fn()}
    />,
  );
  expect(screen.getAllByRole('alert')).toHaveLength(1);
});

it('marks a streaming answer busy and shows its caret until the stream ends', () => {
  const { rerender } = render(
    <AssistantMessage
      message={message({ streaming: true, outcome: 'streaming' })}
      onSourceActivate={vi.fn()}
    />,
  );
  expect(screen.getByTestId('assistant-message-assistant')).toHaveAttribute('aria-busy', 'true');
  expect(screen.getByTestId('assistant-caret')).toBeInTheDocument();
  rerender(<AssistantMessage message={message()} onSourceActivate={vi.fn()} />);
  expect(screen.getByTestId('assistant-message-assistant')).not.toHaveAttribute('aria-busy');
  expect(screen.queryByTestId('assistant-caret')).toBeNull();
});

it('shows provider failure alert, copies error text, and triggers retry', async () => {
  const user = userEvent.setup();
  const onRetry = vi.fn();
  const writeText = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined);
  render(
    <AssistantMessage
      message={message({ text: '', outcome: 'failed', errorKind: 'providerUnreachable' })}
      onSourceActivate={vi.fn()}
      onRetry={onRetry}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('The AI provider stopped responding.');
  await user.click(screen.getByRole('button', { name: 'Try again' }));
  expect(onRetry).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole('button', { name: 'Copy message' }));
  expect(writeText).toHaveBeenCalledWith(
    'The AI provider stopped responding. Check that it is running, then try again.',
  );
  expect(await screen.findByText('Copied message')).toBeInTheDocument();
});

it('offers no copy control for a message with nothing in it yet', () => {
  render(
    <AssistantMessage
      message={message({ text: '', streaming: true, outcome: 'streaming' })}
      onSourceActivate={vi.fn()}
    />,
  );
  expect(screen.queryByRole('button', { name: 'Copy message' })).toBeNull();
});
