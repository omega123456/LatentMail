import { useState } from 'react';
import { assistantStatusPhase, type AssistantStatusPhase } from '@/lib/ai/assistant-status';
import type { AssistantMessage } from '@/stores/assistant';

function nextAnnouncement(phase: AssistantStatusPhase, lastWaitKey: string | null) {
  const waiting = phase.kind === 'modelWaiting';
  const repeatedWait = waiting && phase.key === lastWaitKey;
  return {
    key: phase.key,
    lastWaitKey: waiting ? phase.key : lastWaitKey,
    announcement: repeatedWait ? '' : phase.announcement,
  };
}

export function AssistantStatusAnnouncer({ message }: { message: AssistantMessage }) {
  const phase = assistantStatusPhase(message);
  const [live, setLive] = useState(() => nextAnnouncement(phase, null));
  if (phase.key !== live.key) setLive(nextAnnouncement(phase, live.lastWaitKey));
  return (
    <span role="status" aria-live="polite" aria-atomic="true" className="sr-only">
      <span key={live.key}>{live.announcement}</span>
    </span>
  );
}
