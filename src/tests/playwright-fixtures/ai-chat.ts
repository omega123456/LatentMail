import { getTime, parseISO, secondsToMilliseconds } from 'date-fns';
import type { AiChatEvent, AiChatEventIdentity, IpcCommandMap } from '@/lib/types/ipc';
import { DEFAULT_CONTEXT_WINDOW_TOKENS } from '../ai-config-defaults';

const CATALOGUE_TOOL_COUNT = 9;
const SEARCH_RESULT_COUNT = 2;
const BILL_RESULT_COUNT = 14;
const BILL_MORE_COUNT = 11;
const COMPACTION_BEFORE = 14;
const COMPACTION_AFTER = 1;
const THINKING_DURATION_SECONDS = 3;
const SEARCH_DURATION_MS = 400;
const FAILED_ATTACHMENT_DURATION_MS = 200;
const CATALOGUE_DURATION_MS = 40;
const FINAL_ROUND = 2;
const REFERENCE_FIVE = 5;
const REFERENCE_EIGHT = 8;
const BILL_ROUND_CALL_COUNT = 2;

const CATALOGUE_TOOL_NAMES = [
  'current_view',
  'mailbox_overview',
  'list_labels',
  'lookup_contacts',
  'search_messages',
  'semantic_search',
  'read_message',
  'read_thread',
  'read_attachment',
];

export const playwrightAiChatRequestId = 'ai-chat-request-1';

export const playwrightAiChatQuestion = 'Which invoices are still unpaid?';

export const playwrightAiChatAnswer = [
  'Two invoices are still open. AutoCare Garage sent **#40218** for £284.50 on 11 August [1], and Harbor Insurance is waiting on the renewal premium [2].',
  '### Open invoices',
  '| Sender | Invoice | Amount |\n|--------|---------|-------:|\n| AutoCare Garage | #40218 | £284.50 |\n| Harbor Insurance | Renewal 2027 | £612.00 |',
].join('\n\n');

export const playwrightAiChatAgentStepsQuestion =
  'How much was my last electricity bill, and did it go up?';

export const playwrightAiChatAgentStepsAnswer =
  'Your November electricity bill was **112.40 GBP** [8], which is 18.75 GBP higher than October at 93.65 GBP [5].';

export const playwrightAiChatReadyConfigs = [
  {
    accountId: 'mail-account',
    email: 'you@example.com',
    displayName: 'Personal',
    enabled: true,
    baseUrl: 'http://localhost:11434/v1/',
    embeddingBaseUrl: null,
    chatModel: 'chat-model',
    embeddingModel: 'nomic-embed-text',
    embeddingDimensions: 768,
    hasApiKey: false,
    hasEmbeddingApiKey: false,
    indexPaused: false,
    thinkingLevel: 'medium',
    thinkingBudgetTokens: null,
    contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
  },
] satisfies IpcCommandMap['read_ai_configs']['result'];

export const playwrightAiChatReadyIndexStatuses = [
  {
    accountId: 'mail-account',
    state: 'complete',
    indexed: 4000,
    total: 4000,
    indexedMessages: 4000,
    totalEligibleMessages: 4000,
    indexedPassages: 12000,
    paused: false,
    error: null,
  },
] satisfies IpcCommandMap['read_ai_index_status']['result'];

export const playwrightAiChatSources = [
  {
    reference: 1,
    senderName: 'AutoCare Garage',
    senderAddress: 'billing@autocare.example',
    subject: 'Invoice #40218 — service and parts',
    sentAtMillis: getTime(parseISO('2026-08-11T09:12:00Z')),
    messageId: 'message-40218',
    threadId: 'thread-1',
  },
  {
    reference: 2,
    senderName: 'Harbor Insurance',
    senderAddress: 'renewals@harbor.example',
    subject: 'Policy renewal quote 2027',
    sentAtMillis: getTime(parseISO('2026-08-09T16:04:00Z')),
    messageId: 'message-88104',
    threadId: 'thread-2',
  },
];

export const playwrightAiChatAgentStepsSources = [
  {
    reference: REFERENCE_EIGHT,
    senderName: 'Northgrid Energy',
    senderAddress: 'billing@northgrid.co.uk',
    subject: 'Your November bill is ready',
    sentAtMillis: getTime(parseISO('2026-12-03T08:30:00Z')),
    messageId: 'message-bill-nov',
    threadId: 'thread-1',
  },
  {
    reference: REFERENCE_FIVE,
    senderName: 'Northgrid Energy',
    senderAddress: 'billing@northgrid.co.uk',
    subject: 'Your October bill is ready',
    sentAtMillis: getTime(parseISO('2026-11-04T08:30:00Z')),
    messageId: 'message-bill-oct',
    threadId: 'thread-2',
  },
];

function catalogueEvents(identity: AiChatEventIdentity): AiChatEvent[] {
  return [
    {
      ...identity,
      kind: 'toolCallStarted',
      callId: 'call-catalogue',
      round: 0,
      callsInRound: 1,
      tool: 'list_tools',
      target: null,
      input: {},
    },
    {
      ...identity,
      kind: 'toolCallFinished',
      callId: 'call-catalogue',
      round: 0,
      outcome: 'done',
      count: CATALOGUE_TOOL_COUNT,
      preview: [],
      moreCount: 0,
      references: [],
      error: null,
      durationMillis: CATALOGUE_DURATION_MS,
      catalogue: {
        toolNames: CATALOGUE_TOOL_NAMES,
        added: [],
        removed: [],
        firstRun: true,
      },
    },
  ];
}

function billRoundEvents(identity: AiChatEventIdentity): AiChatEvent[] {
  return [
    {
      ...identity,
      kind: 'toolCallStarted',
      callId: 'call-search-bills',
      round: 1,
      callsInRound: BILL_ROUND_CALL_COUNT,
      tool: 'search_messages',
      target: 'from:billing@northgrid.co.uk',
      input: { query: 'from:billing@northgrid.co.uk' },
    },
    {
      ...identity,
      kind: 'toolCallStarted',
      callId: 'call-attachment-fail',
      round: 1,
      callsInRound: BILL_ROUND_CALL_COUNT,
      tool: 'read_attachment',
      target: 'scan-0412.jpg',
      input: { ref: REFERENCE_EIGHT, attachment: 1 },
    },
    {
      ...identity,
      kind: 'toolCallFinished',
      callId: 'call-search-bills',
      round: 1,
      outcome: 'done',
      count: BILL_RESULT_COUNT,
      preview: [
        '[8] 2026-12-03 · Northgrid Energy · Your November bill is ready',
        '[5] 2026-11-04 · Northgrid Energy · Your October bill is ready',
      ],
      moreCount: BILL_MORE_COUNT,
      references: [REFERENCE_FIVE, REFERENCE_EIGHT],
      error: null,
      durationMillis: SEARCH_DURATION_MS,
      catalogue: null,
    },
    {
      ...identity,
      kind: 'toolCallFinished',
      callId: 'call-attachment-fail',
      round: 1,
      outcome: 'failed',
      count: null,
      preview: [],
      moreCount: 0,
      references: [],
      error:
        'This file is an image. Only text files, calendar invites, attached emails and PDFs can be read.',
      durationMillis: FAILED_ATTACHMENT_DURATION_MS,
      catalogue: null,
    },
  ];
}

const INVOICE_REFERENCES = [1, 2];
const INVOICE_INPUT_TOKENS = 6144;
const BILL_INPUT_TOKENS = 13200;

function contextUsage(identity: AiChatEventIdentity, inputTokens: number): AiChatEvent {
  return {
    ...identity,
    kind: 'contextUsage',
    inputTokens: inputTokens,
    contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
    estimated: true,
  };
}

export function playwrightAiChatStream(identity: AiChatEventIdentity): AiChatEvent[] {
  return [
    { ...identity, kind: 'started' },
    ...catalogueEvents(identity),
    { ...identity, kind: 'modelWaiting', round: 1, phase: 'model' },
    {
      ...identity,
      kind: 'toolCallStarted',
      callId: 'call-search',
      round: 1,
      callsInRound: 1,
      tool: 'search_messages',
      target: 'invoice unpaid',
      input: { query: 'invoice unpaid' },
    },
    {
      ...identity,
      kind: 'toolCallFinished',
      callId: 'call-search',
      round: 1,
      outcome: 'done',
      count: SEARCH_RESULT_COUNT,
      preview: [
        '[1] 11 Aug 2026 · AutoCare Garage · Invoice #40218 — service and parts',
        '[2] 9 Aug 2026 · Harbor Insurance · Policy renewal quote 2027',
      ],
      moreCount: 0,
      references: INVOICE_REFERENCES,
      error: null,
      durationMillis: SEARCH_DURATION_MS,
      catalogue: null,
    },
    { ...identity, kind: 'modelWaiting', round: FINAL_ROUND, phase: 'model' },
    {
      ...identity,
      kind: 'textDelta',
      partId: 'text-final',
      round: FINAL_ROUND,
      text: playwrightAiChatAnswer,
    },
    contextUsage(identity, INVOICE_INPUT_TOKENS),
    { ...identity, kind: 'sources', sources: playwrightAiChatSources },
    { ...identity, kind: 'done', outcome: 'complete', finalRound: FINAL_ROUND, error: null },
  ];
}

export function playwrightAiChatAgentStepsStream(identity: AiChatEventIdentity): AiChatEvent[] {
  return [
    { ...identity, kind: 'started' },
    {
      ...identity,
      kind: 'compactionStarted',
      partId: 'compaction-1',
      scope: 'earlierQuestions',
      round: null,
    },
    {
      ...identity,
      kind: 'compactionFinished',
      partId: 'compaction-1',
      mode: 'summarised',
      messagesBefore: COMPACTION_BEFORE,
      messagesAfter: COMPACTION_AFTER,
      summary: 'Earlier questions covered Hartley Print invoices [41][44].',
      foldsEarlierSummary: false,
    },
    ...catalogueEvents(identity),
    { ...identity, kind: 'modelWaiting', round: 1, phase: 'model' },
    {
      ...identity,
      kind: 'thinkingDelta',
      partId: 'thinking-1',
      round: 1,
      text: 'Search for Northgrid Energy electricity bills and compare November against October.',
    },
    {
      ...identity,
      kind: 'thinkingFinished',
      partId: 'thinking-1',
      round: 1,
      durationMillis: secondsToMilliseconds(THINKING_DURATION_SECONDS),
      returned: true,
    },
    ...billRoundEvents(identity),
    { ...identity, kind: 'modelWaiting', round: FINAL_ROUND, phase: 'model' },
    {
      ...identity,
      kind: 'textDelta',
      partId: 'text-final-steps',
      round: FINAL_ROUND,
      text: playwrightAiChatAgentStepsAnswer,
    },
    contextUsage(identity, BILL_INPUT_TOKENS),
    { ...identity, kind: 'sources', sources: playwrightAiChatAgentStepsSources },
    { ...identity, kind: 'done', outcome: 'complete', finalRound: FINAL_ROUND, error: null },
  ];
}
