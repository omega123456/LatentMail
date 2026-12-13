import type { AiEndpoint } from '@/lib/types/ipc';

export function embeddingModelsEndpoint(embeddingBaseUrl: string | null): AiEndpoint {
  return embeddingBaseUrl === null ? 'shared' : 'embedding';
}
