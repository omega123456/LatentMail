import { expect, it } from 'vitest';
import {
  applyCompactionFinished,
  applyCompactionStarted,
  applyTextDelta,
  applyThinkingDelta,
  applyThinkingFinished,
  applyToolCallFinished,
  applyToolCallStarted,
  extractVisibleText,
  hasFailedCompaction,
  mergeKnownReferences,
  settlePartsOnOutcome,
  toggleDisclosureOverride,
  type AssistantMessagePart,
} from '@/stores/assistant/parts';

const THINKING_MS = 3000;
const TOOL_MS = 450;
const STARTED_AT_MS = 10_000;
const BEFORE_COUNT = 14;
const AFTER_COUNT = 1;
const REF_FIVE = 5;
const REF_EIGHT = 8;
const CALLS_IN_ROUND = 2;

it('appends and accumulates thinking deltas, and finishes both returned and non-returned thinking', () => {
  let parts: AssistantMessagePart[] = [];
  parts = applyThinkingDelta(parts, { partId: 'th-1', round: 1, text: 'First ' });
  parts = applyThinkingDelta(parts, { partId: 'th-1', round: 1, text: 'thought.' });
  parts = applyThinkingFinished(parts, {
    partId: 'th-1',
    round: 1,
    durationMillis: THINKING_MS,
    returned: true,
  });
  expect(parts[0]).toMatchObject({
    kind: 'thinking',
    text: 'First thought.',
    finished: true,
    durationMillis: THINKING_MS,
    returned: true,
  });

  parts = applyThinkingFinished(parts, {
    partId: 'th-none',
    round: 1,
    durationMillis: THINKING_MS,
    returned: false,
  });
  expect(parts[1]).toMatchObject({
    kind: 'thinking',
    partId: 'th-none',
    text: '',
    finished: true,
    returned: false,
  });
});

it('appends and accumulates text parts and extracts the latest text', () => {
  let parts: AssistantMessagePart[] = [];
  expect(extractVisibleText(parts)).toBe('');
  parts = applyTextDelta(parts, { partId: 'tx-1', round: 1, text: 'Interim' });
  parts = applyTextDelta(parts, { partId: 'tx-2', round: 2, text: 'Final ' });
  parts = applyTextDelta(parts, { partId: 'tx-2', round: 2, text: 'answer.' });
  expect(extractVisibleText(parts)).toBe('Final answer.');
});

it('tracks tool call lifecycle and settles running calls on stop or failure', () => {
  let parts: AssistantMessagePart[] = [];
  parts = applyToolCallStarted(parts, {
    callId: 'c-1',
    round: 1,
    callsInRound: CALLS_IN_ROUND,
    tool: 'search_messages',
    target: 'invoice',
    input: { query: 'invoice' },
    firstRun: false,
  });
  parts = applyToolCallStarted(parts, {
    callId: 'c-2',
    round: 1,
    callsInRound: CALLS_IN_ROUND,
    tool: 'read_message',
    target: '[5] Bill',
    input: { ref: REF_FIVE },
    firstRun: false,
  });
  parts = applyToolCallFinished(parts, {
    callId: 'c-1',
    outcome: 'done',
    count: 1,
    preview: ['[5] Bill'],
    moreCount: 0,
    error: null,
    durationMillis: TOOL_MS,
    catalogue: null,
  });

  const stopped = settlePartsOnOutcome(parts, 'stopped');
  expect(stopped[0]).toMatchObject({ status: 'done' });
  expect(stopped[1]).toMatchObject({ status: 'stopped' });

  const failed = settlePartsOnOutcome(parts, 'failed');
  expect(failed[1]).toMatchObject({ status: 'notFinished' });
});

it('tracks compaction lifecycle, detects failed compaction, and drops running compaction on stop', () => {
  let parts: AssistantMessagePart[] = [];
  parts = applyCompactionStarted(parts, {
    partId: 'cmp-1',
    scope: 'earlierQuestions',
    round: null,
    startedAtMillis: STARTED_AT_MS,
  });
  expect(settlePartsOnOutcome(parts, 'stopped')).toHaveLength(0);

  parts = applyCompactionFinished(parts, {
    partId: 'cmp-1',
    mode: 'failed',
    messagesBefore: BEFORE_COUNT,
    messagesAfter: AFTER_COUNT,
    summary: null,
    foldsEarlierSummary: false,
  });
  expect(hasFailedCompaction(parts)).toBe(true);
});

it('merges known references without duplicates and toggles disclosure overrides', () => {
  const initial = mergeKnownReferences([], [REF_FIVE, REF_EIGHT]);
  expect(initial).toEqual([REF_FIVE, REF_EIGHT]);
  expect(mergeKnownReferences(initial, [REF_FIVE])).toEqual([REF_FIVE, REF_EIGHT]);
  expect(mergeKnownReferences(initial, [])).toBe(initial);

  const overrides = toggleDisclosureOverride({}, 'group-1', true);
  expect(overrides).toEqual({ 'group-1': false });
});
