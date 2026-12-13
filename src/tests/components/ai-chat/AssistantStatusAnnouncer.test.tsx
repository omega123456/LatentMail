import { render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { AssistantStatusAnnouncer } from '@/components/ai-chat/AssistantStatusAnnouncer';
import type { AssistantMessage } from '@/stores/assistant';
import {
  assistantMessage,
  compactionPart,
  textPart,
  thinkingPart,
  toolCallPart,
} from '@/tests/lib/ai/assistant-status-fixtures';

const SECOND_ROUND = 2;
const TWO_CALLS = 2;

function announcedNode(): Element | null {
  return screen.getByRole('status').firstElementChild;
}

function renderAnnouncer(message: AssistantMessage) {
  const view = render(<AssistantStatusAnnouncer message={message} />);
  const announce = (next: AssistantMessage) =>
    view.rerender(<AssistantStatusAnnouncer message={next} />);
  return { announce };
}

it('renders a polite atomic status line', () => {
  renderAnnouncer(assistantMessage({ outcome: 'stopped', streaming: false }));

  const status = screen.getByRole('status');
  expect(status).toHaveAttribute('aria-live', 'polite');
  expect(status).toHaveAttribute('aria-atomic', 'true');
  expect(status).toHaveTextContent('Stopped');
});

it('announces each wait once even if compaction separates two attempts', () => {
  const modelWait = {
    kind: 'modelWaiting',
    requestId: 'request-1',
    sessionId: 'session-1',
    accountId: 'account-1',
    round: 1,
    phase: 'model',
  } as const;
  const { announce } = renderAnnouncer(assistantMessage({ modelWait }));
  expect(announcedNode()).toHaveTextContent('Waiting for the model…');
  const parts = [compactionPart()];
  announce(assistantMessage({ parts }));
  expect(announcedNode()).toHaveTextContent('Earlier messages summarised');
  announce(assistantMessage({ modelWait, parts }));
  expect(announcedNode()).toBeEmptyDOMElement();
  announce(assistantMessage({ modelWait: { ...modelWait, round: SECOND_ROUND } }));
  expect(announcedNode()).toHaveTextContent('Waiting for the model…');
  announce(
    assistantMessage({ modelWait: { ...modelWait, round: SECOND_ROUND, phase: 'finalAnswer' } }),
  );
  expect(announcedNode()).toHaveTextContent('Preparing the final answer…');
});

it('announces a multi-tool round once, with its full count, as soon as its starts arrive', () => {
  const { announce } = renderAnnouncer(assistantMessage({ parts: [thinkingPart()] }));
  const answeringNode = announcedNode();

  announce(
    assistantMessage({
      parts: [thinkingPart(), toolCallPart({ callId: 'c1', callsInRound: TWO_CALLS })],
    }),
  );
  expect(announcedNode()).toBe(answeringNode);
  expect(screen.getByRole('status')).toHaveTextContent('Answering');

  announce(
    assistantMessage({
      parts: [
        thinkingPart(),
        toolCallPart({ callId: 'c1', callsInRound: TWO_CALLS }),
        toolCallPart({ callId: 'c2', callsInRound: TWO_CALLS }),
      ],
    }),
  );
  const runningNode = announcedNode();
  expect(runningNode).not.toBe(answeringNode);
  expect(screen.getByRole('status')).toHaveTextContent('Running 2 tools');

  announce(
    assistantMessage({
      parts: [
        thinkingPart(),
        toolCallPart({ callId: 'c1', callsInRound: TWO_CALLS, status: 'done' }),
        toolCallPart({ callId: 'c2', callsInRound: TWO_CALLS, status: 'done' }),
      ],
    }),
  );
  expect(announcedNode()).toBe(runningNode);
  expect(screen.getByRole('status')).toHaveTextContent('Running 2 tools');
});

it('never re-announces a round from one to two tools when its first call fails at once', () => {
  const failedFirst = toolCallPart({ callId: 'c1', callsInRound: TWO_CALLS, status: 'failed' });
  const { announce } = renderAnnouncer(assistantMessage({ parts: [thinkingPart()] }));

  announce(assistantMessage({ parts: [thinkingPart(), failedFirst] }));
  expect(screen.getByRole('status')).not.toHaveTextContent('Running 1 tool');

  announce(
    assistantMessage({
      parts: [thinkingPart(), failedFirst, toolCallPart({ callId: 'c2', callsInRound: TWO_CALLS })],
    }),
  );
  const runningNode = announcedNode();
  expect(screen.getByRole('status')).toHaveTextContent('Running 2 tools');

  announce(
    assistantMessage({
      parts: [
        thinkingPart(),
        failedFirst,
        toolCallPart({ callId: 'c2', callsInRound: TWO_CALLS, status: 'done' }),
      ],
    }),
  );
  expect(announcedNode()).toBe(runningNode);
});

it('announces two consecutive rounds of the same size separately', () => {
  const firstRound = [toolCallPart({ callId: 'c1', status: 'done' })];
  const { announce } = renderAnnouncer(assistantMessage({ parts: firstRound }));
  const firstRoundNode = announcedNode();
  expect(screen.getByRole('status')).toHaveTextContent('Running 1 tool');

  announce(
    assistantMessage({
      parts: [...firstRound, toolCallPart({ callId: 'c2', round: SECOND_ROUND, status: 'done' })],
    }),
  );

  expect(screen.getByRole('status')).toHaveTextContent('Running 1 tool');
  expect(announcedNode()).not.toBe(firstRoundNode);
});

it('leaves Running once answer text streams and keeps it steady across tokens', () => {
  const toolRound = [toolCallPart({ callId: 'c1', status: 'done' })];
  const { announce } = renderAnnouncer(assistantMessage({ parts: toolRound }));
  expect(screen.getByRole('status')).toHaveTextContent('Running 1 tool');

  announce(
    assistantMessage({
      parts: [...toolRound, textPart({ partId: 'text-2', round: SECOND_ROUND, text: 'The' })],
    }),
  );
  const answeringNode = announcedNode();
  expect(screen.getByRole('status')).toHaveTextContent('Answering');

  announce(
    assistantMessage({
      parts: [
        ...toolRound,
        textPart({ partId: 'text-2', round: SECOND_ROUND, text: 'The bill went up' }),
      ],
    }),
  );
  expect(announcedNode()).toBe(answeringNode);
  expect(screen.getByRole('status')).toHaveTextContent('Answering');
  expect(screen.getByRole('status')).not.toHaveTextContent('The bill went up');
});

it('replaces the Running status when the answer finishes', () => {
  const toolRound = [toolCallPart({ callId: 'c1', status: 'done' })];
  const { announce } = renderAnnouncer(assistantMessage({ parts: toolRound }));

  announce(assistantMessage({ parts: toolRound, outcome: 'complete', streaming: false }));

  expect(screen.getByRole('status')).toHaveTextContent('Answer ready');
});
