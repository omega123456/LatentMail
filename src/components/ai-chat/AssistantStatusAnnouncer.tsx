import { assistantStatusPhase } from '@/lib/ai/assistant-status';
import type { AssistantMessage } from '@/stores/assistant';

export function AssistantStatusAnnouncer({ message }: { message: AssistantMessage }) {
  const phase = assistantStatusPhase(message);
  return (
    <span role="status" aria-live="polite" aria-atomic="true" className="sr-only">
      <span key={phase.key}>{phase.announcement}</span>
    </span>
  );
}
