export interface Account {
  id: string;
  email: string;
  displayName: string;
  avatarUrl: string | null;
  needsReauthentication: boolean;
}

export type AiEndpoint = 'shared' | 'embedding';

export type ThinkingLevel = 'none' | 'low' | 'medium' | 'high' | 'xhigh';

export interface AiConfig {
  accountId: string;
  email: string;
  displayName: string;
  enabled: boolean;
  baseUrl: string | null;
  embeddingBaseUrl: string | null;
  chatModel: string | null;
  embeddingModel: string | null;
  embeddingDimensions: number | null;
  hasApiKey: boolean;
  hasEmbeddingApiKey: boolean;
  indexPaused: boolean;
  thinkingLevel: ThinkingLevel;
  thinkingBudgetTokens: number | null;
  contextWindowTokens: number;
}

export interface AiIndexStatus {
  accountId: string;
  state:
    | 'notStarted'
    | 'preparing'
    | 'building'
    | 'complete'
    | 'partial'
    | 'paused'
    | 'interrupted'
    | 'unavailable'
    | 'needsRebuild';
  indexed: number;
  total: number;
  indexedMessages: number;
  totalEligibleMessages: number;
  indexedPassages: number;
  paused: boolean;
  error: string | null;
}

export interface AiModel {
  id: string;
  ownedBy: string | null;
}

export interface AiChatSource {
  reference: number;
  senderName: string;
  senderAddress: string;
  subject: string;
  sentAtMillis: number;
  messageId: string;
  threadId: string;
}

export type AiChatErrorKind =
  | 'providerUnreachable'
  | 'authentication'
  | 'rateLimited'
  | 'providerError'
  | 'invalidResponse'
  | 'toolsUnsupported'
  | 'contextExceeded'
  | 'reasoningBudget';

export type AiChatOutcome = 'complete' | 'stopped' | 'failed' | 'roundLimit' | 'searchStalled';

export interface AiChatModelWait {
  round: number;
  phase: 'model' | 'finalAnswer';
}

export type AiChatCompactionScope = 'earlierQuestions' | 'currentQuestion';

export type AiChatCompactionMode = 'summarised' | 'fallback' | 'failed';

export interface AiChatCatalogue {
  toolNames: string[];
  added: string[];
  removed: string[];
  firstRun: boolean;
}

export interface AiChatEventIdentity {
  requestId: string;
  sessionId: string;
  accountId: string;
}

export interface AiChatContextUsage {
  inputTokens: number;
  contextWindowTokens: number;
  estimated: boolean;
}

export type AiChatEvent = AiChatEventIdentity &
  (
    | { kind: 'started' }
    | ({ kind: 'modelWaiting' } & AiChatModelWait)
    | ({ kind: 'contextUsage' } & AiChatContextUsage)
    | { kind: 'thinkingDelta'; partId: string; round: number; text: string }
    | {
        kind: 'thinkingFinished';
        partId: string;
        round: number;
        durationMillis: number;
        returned: boolean;
      }
    | { kind: 'textDelta'; partId: string; round: number; text: string }
    | {
        kind: 'toolCallStarted';
        callId: string;
        round: number;
        callsInRound: number;
        tool: string;
        target: string | null;
        input: Record<string, unknown>;
      }
    | {
        kind: 'toolCallFinished';
        callId: string;
        round: number;
        outcome: 'done' | 'failed';
        count: number | null;
        preview: string[];
        moreCount: number;
        references: number[];
        error: string | null;
        durationMillis: number;
        catalogue: AiChatCatalogue | null;
      }
    | {
        kind: 'compactionStarted';
        partId: string;
        scope: AiChatCompactionScope;
        round: number | null;
      }
    | {
        kind: 'compactionFinished';
        partId: string;
        mode: AiChatCompactionMode;
        messagesBefore: number;
        messagesAfter: number;
        summary: string | null;
        foldsEarlierSummary: boolean;
      }
    | { kind: 'sources'; sources: AiChatSource[] }
    | {
        kind: 'done';
        outcome: AiChatOutcome;
        finalRound: number;
        error: { kind: AiChatErrorKind } | null;
      }
  );
