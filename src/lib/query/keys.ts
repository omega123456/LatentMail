import type { AiEndpoint, ConversationEntryScope, SearchScope } from '@/lib/types/ipc';

export const queryKeys = {
  accounts: ['accounts'] as const,
  aiConfigs: ['aiConfigs'] as const,
  aiIndexStatuses: ['aiIndexStatuses'] as const,
  aiConnection: (accountId: string, endpoint: AiEndpoint) =>
    ['aiConnection', accountId, endpoint] as const,
  aiModels: (accountId: string, endpoint: AiEndpoint, revision: number) =>
    ['aiModels', accountId, endpoint, revision] as const,
  labels: (accountId: string) => ['labels', accountId] as const,
  contacts: (accountId: string, query: string) => ['contacts', accountId, query] as const,
  threads: (accountId: string, mailboxId: string) => ['threads', accountId, mailboxId] as const,
  threadsForAccount: (accountId: string) => ['threads', accountId] as const,
  search: (accountId: string, query: string, scope: SearchScope) =>
    ['search', accountId, query, JSON.stringify(scope)] as const,
  searchForAccount: (accountId: string) => ['search', accountId] as const,
  searchTotal: (accountId: string, query: string, scope: SearchScope) =>
    ['searchTotal', accountId, query, JSON.stringify(scope)] as const,
  searchTotalsForAccount: (accountId: string) => ['searchTotal', accountId] as const,
  parsedSearchQuery: (query: string) => ['parsedSearchQuery', query] as const,
  conversation: (input: {
    accountId: string;
    threadId: string;
    policyKey: string;
    entryScope: ConversationEntryScope;
  }) =>
    [
      'conversation',
      input.accountId,
      input.threadId,
      input.policyKey,
      JSON.stringify(input.entryScope),
    ] as const,
  conversationThread: (accountId: string, threadId: string) =>
    ['conversation', accountId, threadId] as const,
  conversationsForAccount: (accountId: string) => ['conversation', accountId] as const,
  messageBodiesForMessage: (accountId: string, messageId: string) =>
    ['messageBody', accountId, messageId] as const,
  messageBody: (input: {
    accountId: string;
    messageId: string;
    policyKey: string;
    entryScope: ConversationEntryScope;
  }) =>
    [
      'messageBody',
      input.accountId,
      input.messageId,
      input.policyKey,
      JSON.stringify(input.entryScope),
    ] as const,
  syncStatus: (accountId: string) => ['syncStatus', accountId] as const,
  traversalStatus: (accountId: string) => ['traversalStatus', accountId] as const,
  senderAvatar: (domain: string) => ['senderAvatar', domain] as const,
  accountAvatar: (accountId: string) => ['accountAvatar', accountId] as const,
  queueOperations: ['queueOperations'] as const,
  logEntries: ['logEntries'] as const,
  appUpdate: ['appUpdate'] as const,
  messageSource: (accountId: string, messageId: string) =>
    ['messageSource', accountId, messageId] as const,
  cachedAttachment: (accountId: string, messageId: string, attachmentId: string) =>
    ['cachedAttachment', accountId, messageId, attachmentId] as const,
  attachmentText: (accountId: string, messageId: string, attachmentId: string) =>
    ['attachmentText', accountId, messageId, attachmentId] as const,
};
