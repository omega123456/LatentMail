import type { IpcCommandMap } from '@/lib/types/ipc';

const DEFAULT_CONTEXT_WINDOW_TOKENS = 32_768;

export const playwrightAiConfigs = [
  {
    accountId: 'mail-account',
    email: 'you@example.com',
    displayName: 'Personal',
    enabled: true,
    baseUrl: 'http://localhost:11434/v1/',
    chatModel: null,
    embeddingModel: 'nomic-embed-text',
    embeddingDimensions: 768,
    hasApiKey: false,
    indexPaused: false,
    thinkingEnabled: true,
    contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
  },
  {
    accountId: 'reauth-account',
    email: 'work@example.com',
    displayName: 'Work',
    enabled: true,
    baseUrl: 'https://api.example.com/v1/',
    chatModel: 'chat-model',
    embeddingModel: 'embed-model',
    embeddingDimensions: 1536,
    hasApiKey: true,
    indexPaused: false,
    thinkingEnabled: false,
    contextWindowTokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
  },
] satisfies IpcCommandMap['read_ai_configs']['result'];

export const playwrightAiIndexStatuses = [
  {
    accountId: 'mail-account',
    state: 'building',
    indexed: 1240,
    total: 4000,
    indexedMessages: 1240,
    totalEligibleMessages: 4000,
    indexedPassages: 3720,
    paused: false,
    error: null,
  },
  {
    accountId: 'reauth-account',
    state: 'complete',
    indexed: 800,
    total: 800,
    indexedMessages: 800,
    totalEligibleMessages: 800,
    indexedPassages: 2400,
    paused: false,
    error: null,
  },
] satisfies IpcCommandMap['read_ai_index_status']['result'];

export const playwrightAiModels = [
  { id: 'nomic-embed-text', ownedBy: 'local' },
  { id: 'embed-model', ownedBy: 'provider' },
  { id: 'chat-model', ownedBy: 'provider' },
] satisfies IpcCommandMap['list_ai_models']['result'];

export const playwrightNoAiIndexStatuses: IpcCommandMap['read_ai_index_status']['result'] = [];
