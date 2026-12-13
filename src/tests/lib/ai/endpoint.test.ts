import { expect, it } from 'vitest';
import { embeddingModelsEndpoint } from '@/lib/ai/endpoint';

it('lists embedding models from the shared endpoint until an override is saved', () => {
  expect(embeddingModelsEndpoint(null)).toBe('shared');
  expect(embeddingModelsEndpoint('http://127.0.0.1:1234/v1/')).toBe('embedding');
});
