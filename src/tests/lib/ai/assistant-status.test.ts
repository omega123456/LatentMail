import { expect, it } from 'vitest';
import { assistantStatusPhase } from '@/lib/ai/assistant-status';
import {
  assistantMessage,
  compactionPart,
  textPart,
  thinkingPart,
  toolCallPart,
} from './assistant-status-fixtures';

const SECOND_ROUND = 2;
const TWO_CALLS = 2;
const THREE_CALLS = 3;

it('stays silent for user messages and failed answers', () => {
  expect(assistantStatusPhase(assistantMessage({ role: 'user' })).announcement).toBe('');
  expect(
    assistantStatusPhase(assistantMessage({ outcome: 'failed', streaming: false })).announcement,
  ).toBe('');
});

it('keeps one Answering phase while thinking and text tokens stream', () => {
  const opening = assistantStatusPhase(assistantMessage());
  const streaming = assistantStatusPhase(
    assistantMessage({ parts: [thinkingPart(), textPart({ text: 'more tokens' })] }),
  );

  expect(opening.announcement).toBe('Answering');
  expect(streaming).toEqual(opening);
});

it('holds the previous phase until every start of the round has arrived', () => {
  const phase = assistantStatusPhase(
    assistantMessage({
      parts: [thinkingPart(), toolCallPart({ callId: 'c1', callsInRound: TWO_CALLS })],
    }),
  );

  expect(phase.kind).toBe('answering');
  expect(phase.announcement).toBe('Answering');
});

it('announces a round whose tools are all still running once its starts are complete', () => {
  const phase = assistantStatusPhase(
    assistantMessage({
      parts: [
        thinkingPart(),
        toolCallPart({ callId: 'c1', callsInRound: TWO_CALLS }),
        toolCallPart({ callId: 'c2', callsInRound: TWO_CALLS }),
      ],
    }),
  );

  expect(phase.kind).toBe('runningTools');
  expect(phase.announcement).toBe('Running 2 tools');
});

it('does not announce a partial count when a slot-zero call fails before the other starts', () => {
  const failedFirst = toolCallPart({ callId: 'c1', callsInRound: TWO_CALLS, status: 'failed' });
  const beforeSecondStart = assistantStatusPhase(assistantMessage({ parts: [failedFirst] }));
  const afterSecondStart = assistantStatusPhase(
    assistantMessage({
      parts: [failedFirst, toolCallPart({ callId: 'c2', callsInRound: TWO_CALLS })],
    }),
  );

  expect(beforeSecondStart.announcement).toBe('Answering');
  expect(afterSecondStart.announcement).toBe('Running 2 tools');
});

it('keeps one phase identity for a round as its tools finish', () => {
  const allRunning = assistantStatusPhase(
    assistantMessage({
      parts: [
        toolCallPart({ callId: 'c1', callsInRound: THREE_CALLS }),
        toolCallPart({ callId: 'c2', callsInRound: THREE_CALLS }),
        toolCallPart({ callId: 'c3', callsInRound: THREE_CALLS }),
      ],
    }),
  );
  const allSettled = assistantStatusPhase(
    assistantMessage({
      parts: [
        toolCallPart({ callId: 'c1', callsInRound: THREE_CALLS, status: 'done' }),
        toolCallPart({ callId: 'c2', callsInRound: THREE_CALLS, status: 'failed' }),
        toolCallPart({ callId: 'c3', callsInRound: THREE_CALLS, status: 'done' }),
      ],
    }),
  );

  expect(allRunning.announcement).toBe('Running 3 tools');
  expect(allSettled).toEqual(allRunning);
});

it('gives consecutive rounds with the same tool count distinct phase identities', () => {
  const firstRound = [toolCallPart({ callId: 'c1', status: 'done' })];
  const afterFirstRound = assistantStatusPhase(assistantMessage({ parts: firstRound }));
  const afterSecondRound = assistantStatusPhase(
    assistantMessage({
      parts: [...firstRound, toolCallPart({ callId: 'c2', round: SECOND_ROUND, status: 'done' })],
    }),
  );

  expect(afterFirstRound.announcement).toBe('Running 1 tool');
  expect(afterSecondRound.announcement).toBe('Running 1 tool');
  expect(afterSecondRound.key).not.toBe(afterFirstRound.key);
});

it('ignores the round-zero catalogue row', () => {
  const phase = assistantStatusPhase(
    assistantMessage({ parts: [toolCallPart({ tool: 'list_tools', round: 0, status: 'done' })] }),
  );

  expect(phase.announcement).toBe('Answering');
});

it('moves from Running back to a fresh Answering phase once the next round streams', () => {
  const toolRound = [toolCallPart({ callId: 'c1', status: 'done' })];
  const opening = assistantStatusPhase(assistantMessage());
  const answering = assistantStatusPhase(
    assistantMessage({
      parts: [
        ...toolRound,
        thinkingPart({ partId: 'thinking-2', round: SECOND_ROUND }),
        textPart({ partId: 'text-2', round: SECOND_ROUND }),
      ],
    }),
  );

  expect(answering.kind).toBe('answering');
  expect(answering.announcement).toBe('Answering');
  expect(answering.key).not.toBe(opening.key);
});

it('announces a finished summary and ignores running or failed compactions', () => {
  const summarised = assistantStatusPhase(assistantMessage({ parts: [compactionPart()] }));
  const fallback = assistantStatusPhase(
    assistantMessage({ parts: [compactionPart({ partId: 'compaction-2', status: 'fallback' })] }),
  );
  const running = assistantStatusPhase(
    assistantMessage({ parts: [compactionPart({ status: 'running' })] }),
  );
  const failed = assistantStatusPhase(
    assistantMessage({ parts: [compactionPart({ status: 'failed' })] }),
  );

  expect(summarised.announcement).toBe('Earlier messages summarised');
  expect(fallback.announcement).toBe('Earlier messages summarised');
  expect(fallback.key).not.toBe(summarised.key);
  expect(running.announcement).toBe('Answering');
  expect(failed.announcement).toBe('Answering');
});

it('lets a later summary replace a settled tool round', () => {
  const phase = assistantStatusPhase(
    assistantMessage({
      parts: [toolCallPart({ callId: 'c1', status: 'done' }), compactionPart()],
    }),
  );

  expect(phase.announcement).toBe('Earlier messages summarised');
});

it('announces completion with the source count and a stop', () => {
  const source = {
    reference: 1,
    senderName: 'A',
    senderAddress: 'a@example.com',
    subject: 'S',
    sentAtMillis: 0,
    messageId: 'm1',
    threadId: 't1',
  };

  expect(
    assistantStatusPhase(assistantMessage({ outcome: 'complete', streaming: false })).announcement,
  ).toBe('Answer ready');
  expect(
    assistantStatusPhase(
      assistantMessage({ outcome: 'roundLimit', streaming: false, sources: [source] }),
    ).announcement,
  ).toBe('Answer ready, 1 source');
  expect(
    assistantStatusPhase(assistantMessage({ outcome: 'stopped', streaming: false })).announcement,
  ).toBe('Stopped');
});
