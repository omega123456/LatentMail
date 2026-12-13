import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import { AssistantTranscript } from '@/components/ai-chat/AssistantTranscript';
import { useAssistantStore, type AssistantMessage } from '@/stores/assistant';

const SCROLLED_TO_BOTTOM = 420;
const CLIENT_HEIGHT = 200;
const SCROLL_HEIGHT = 800;
const SCROLLED_UP_TOP = 100;
const COMPACTION_BEFORE = 14;

const message = (overrides: Partial<AssistantMessage> = {}): AssistantMessage => ({
  id: 'assistant-1',
  role: 'assistant',
  text: 'answer',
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

beforeEach(() => {
  act(() => {
    useAssistantStore.setState({
      sessionId: 'session-1',
      accountId: 'account-1',
      messages: [],
      activeRequestId: null,
      cancelPending: false,
      draft: '',
      historyCursor: null,
      displacedDraft: null,
      knownReferences: [],
      disclosureOverrides: {},
      followBottom: true,
    });
  });
});

it('silences live announcements on the log region so status announcers own announcements', () => {
  render(<AssistantTranscript messages={[]} onSourceActivate={vi.fn()} />);
  const log = screen.getByRole('log');
  expect(log).toHaveAttribute('aria-live', 'off');
});

it('places earlier-question compaction before the current question bubble and wires retry', async () => {
  const user = userEvent.setup();
  const onRetry = vi.fn();
  render(
    <AssistantTranscript
      messages={[
        message({ id: 'user-1', role: 'user', text: 'Follow-up question' }),
        message({
          id: 'assistant-1',
          outcome: 'failed',
          errorKind: 'providerError',
          text: '',
          parts: [
            {
              kind: 'compaction',
              partId: 'cmp-earlier',
              scope: 'earlierQuestions',
              round: null,
              status: 'summarised',
              startedAtMillis: 0,
              messagesBefore: COMPACTION_BEFORE,
              messagesAfter: 1,
              summary: 'Earlier summary',
              foldsEarlierSummary: false,
            },
          ],
        }),
      ]}
      onSourceActivate={vi.fn()}
      onRetry={onRetry}
    />,
  );
  const children = Array.from(screen.getByRole('log').children);
  expect(children[0]).toHaveTextContent('Earlier messages summarised');
  expect(children[1]).toHaveTextContent('Follow-up question');

  await user.click(screen.getByRole('button', { name: 'Try again' }));
  expect(onRetry).toHaveBeenCalledWith('Follow-up question');
});

it('follows the stream while near the bottom and shows Jump to latest when scrolled up', async () => {
  const user = userEvent.setup();
  const { rerender } = render(
    <AssistantTranscript messages={[message({ text: 'a' })]} onSourceActivate={vi.fn()} />,
  );
  const log = screen.getByRole('log');
  Object.defineProperty(log, 'scrollHeight', { configurable: true, value: SCROLLED_TO_BOTTOM });
  rerender(
    <AssistantTranscript
      messages={[message({ text: 'a longer answer' })]}
      onSourceActivate={vi.fn()}
    />,
  );
  expect(log.scrollTop).toBe(SCROLLED_TO_BOTTOM);

  Object.defineProperty(log, 'scrollHeight', { configurable: true, value: SCROLL_HEIGHT });
  Object.defineProperty(log, 'clientHeight', { configurable: true, value: CLIENT_HEIGHT });
  fireEvent.scroll(log, { target: { scrollTop: SCROLLED_UP_TOP } });

  const jumpButton = screen.getByRole('button', { name: 'Jump to latest' });
  expect(jumpButton).toBeInTheDocument();

  await user.click(jumpButton);
  expect(screen.queryByRole('button', { name: 'Jump to latest' })).toBeNull();
  expect(log.scrollTop).toBe(SCROLL_HEIGHT);
});
