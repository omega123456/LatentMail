import type {
  AiChatCatalogue,
  AiChatCompactionMode,
  AiChatCompactionScope,
  AiChatOutcome,
} from '@/lib/types/ipc';
import type { ToolStatusKind } from '@/lib/ai/tool-presentation';

export type AssistantOutcome = 'streaming' | AiChatOutcome;

export type AssistantThinkingPart = {
  kind: 'thinking';
  partId: string;
  round: number;
  text: string;
  finished: boolean;
  durationMillis: number | null;
  returned: boolean;
};

export type AssistantTextPart = {
  kind: 'text';
  partId: string;
  round: number;
  text: string;
};

export type AssistantToolCallPart = {
  kind: 'toolCall';
  callId: string;
  round: number;
  callsInRound: number;
  tool: string;
  target: string | null;
  input: Record<string, unknown>;
  status: ToolStatusKind;
  count: number | null;
  preview: string[];
  moreCount: number;
  error: string | null;
  durationMillis: number | null;
  catalogue: AiChatCatalogue | null;
  firstRun: boolean;
};

export type AssistantCompactionPart = {
  kind: 'compaction';
  partId: string;
  scope: AiChatCompactionScope;
  round: number | null;
  status: 'running' | AiChatCompactionMode;
  startedAtMillis: number;
  messagesBefore: number | null;
  messagesAfter: number | null;
  summary: string | null;
  foldsEarlierSummary: boolean;
};

export type AssistantMessagePart =
  AssistantThinkingPart | AssistantTextPart | AssistantToolCallPart | AssistantCompactionPart;

export type DisclosureOverrides = Record<string, boolean>;

export function applyThinkingDelta(
  parts: AssistantMessagePart[],
  payload: { partId: string; round: number; text: string },
): AssistantMessagePart[] {
  const existingIndex = parts.findIndex(
    (part) => part.kind === 'thinking' && part.partId === payload.partId,
  );
  if (existingIndex === -1) {
    return [
      ...parts,
      {
        kind: 'thinking',
        partId: payload.partId,
        round: payload.round,
        text: payload.text,
        finished: false,
        durationMillis: null,
        returned: true,
      },
    ];
  }
  return parts.map((part, index) => {
    if (index !== existingIndex || part.kind !== 'thinking') return part;
    return { ...part, text: `${part.text}${payload.text}` };
  });
}

export function applyThinkingFinished(
  parts: AssistantMessagePart[],
  payload: { partId: string; round: number; durationMillis: number; returned: boolean },
): AssistantMessagePart[] {
  const existingIndex = parts.findIndex(
    (part) => part.kind === 'thinking' && part.partId === payload.partId,
  );
  if (existingIndex === -1) {
    return [
      ...parts,
      {
        kind: 'thinking',
        partId: payload.partId,
        round: payload.round,
        text: '',
        finished: true,
        durationMillis: payload.durationMillis,
        returned: payload.returned,
      },
    ];
  }
  return parts.map((part, index) => {
    if (index !== existingIndex || part.kind !== 'thinking') return part;
    return {
      ...part,
      finished: true,
      durationMillis: payload.durationMillis,
      returned: payload.returned,
    };
  });
}

export function applyTextDelta(
  parts: AssistantMessagePart[],
  payload: { partId: string; round: number; text: string },
): AssistantMessagePart[] {
  const existingIndex = parts.findIndex(
    (part) => part.kind === 'text' && part.partId === payload.partId,
  );
  if (existingIndex === -1) {
    return [
      ...parts,
      {
        kind: 'text',
        partId: payload.partId,
        round: payload.round,
        text: payload.text,
      },
    ];
  }
  return parts.map((part, index) => {
    if (index !== existingIndex || part.kind !== 'text') return part;
    return { ...part, text: `${part.text}${payload.text}` };
  });
}

export function applyToolCallStarted(
  parts: AssistantMessagePart[],
  payload: {
    callId: string;
    round: number;
    callsInRound: number;
    tool: string;
    target: string | null;
    input: Record<string, unknown>;
    firstRun: boolean;
  },
): AssistantMessagePart[] {
  return [
    ...parts,
    {
      kind: 'toolCall',
      callId: payload.callId,
      round: payload.round,
      callsInRound: payload.callsInRound,
      tool: payload.tool,
      target: payload.target,
      input: payload.input,
      status: 'running',
      count: null,
      preview: [],
      moreCount: 0,
      error: null,
      durationMillis: null,
      catalogue: null,
      firstRun: payload.firstRun,
    },
  ];
}

export function applyToolCallFinished(
  parts: AssistantMessagePart[],
  payload: {
    callId: string;
    outcome: 'done' | 'failed';
    count: number | null;
    preview: string[];
    moreCount: number;
    error: string | null;
    durationMillis: number;
    catalogue: AiChatCatalogue | null;
  },
): AssistantMessagePart[] {
  return parts.map((part) => {
    if (part.kind !== 'toolCall' || part.callId !== payload.callId) return part;
    return {
      ...part,
      status: payload.outcome,
      count: payload.count,
      preview: payload.preview,
      moreCount: payload.moreCount,
      error: payload.error,
      durationMillis: payload.durationMillis,
      catalogue: payload.catalogue,
      firstRun: payload.catalogue?.firstRun ?? part.firstRun,
    };
  });
}

export function applyCompactionStarted(
  parts: AssistantMessagePart[],
  payload: {
    partId: string;
    scope: AiChatCompactionScope;
    round: number | null;
    startedAtMillis: number;
  },
): AssistantMessagePart[] {
  return [
    ...parts,
    {
      kind: 'compaction',
      partId: payload.partId,
      scope: payload.scope,
      round: payload.round,
      status: 'running',
      startedAtMillis: payload.startedAtMillis,
      messagesBefore: null,
      messagesAfter: null,
      summary: null,
      foldsEarlierSummary: false,
    },
  ];
}

export function applyCompactionFinished(
  parts: AssistantMessagePart[],
  payload: {
    partId: string;
    mode: AiChatCompactionMode;
    messagesBefore: number;
    messagesAfter: number;
    summary: string | null;
    foldsEarlierSummary: boolean;
  },
): AssistantMessagePart[] {
  return parts.map((part) => {
    if (part.kind !== 'compaction' || part.partId !== payload.partId) return part;
    return {
      ...part,
      status: payload.mode,
      messagesBefore: payload.messagesBefore,
      messagesAfter: payload.messagesAfter,
      summary: payload.summary,
      foldsEarlierSummary: payload.foldsEarlierSummary,
    };
  });
}

function settleToolStatus(status: ToolStatusKind, outcome: AiChatOutcome): ToolStatusKind {
  if (status !== 'running') return status;
  if (outcome === 'stopped') return 'stopped';
  if (outcome === 'failed') return 'notFinished';
  return status;
}

export function settlePartsOnOutcome(
  parts: AssistantMessagePart[],
  outcome: AiChatOutcome,
): AssistantMessagePart[] {
  const dropRunningCompaction = outcome === 'stopped' || outcome === 'failed';
  return parts
    .filter(
      (part) => !(dropRunningCompaction && part.kind === 'compaction' && part.status === 'running'),
    )
    .map((part) => {
      if (part.kind === 'toolCall') {
        return { ...part, status: settleToolStatus(part.status, outcome) };
      }
      if (part.kind === 'thinking' && !part.finished) {
        return { ...part, finished: true };
      }
      return part;
    });
}

export function mergeKnownReferences(existing: number[], added: number[]): number[] {
  if (added.length === 0) return existing;
  const seen = new Set(existing);
  const next = [...existing];
  for (const reference of added) {
    if (!seen.has(reference)) {
      seen.add(reference);
      next.push(reference);
    }
  }
  return next;
}

export function toggleDisclosureOverride(
  overrides: DisclosureOverrides,
  key: string,
  currentExpanded: boolean,
): DisclosureOverrides {
  return { ...overrides, [key]: !currentExpanded };
}

export function hasFailedCompaction(parts: AssistantMessagePart[]): boolean {
  return parts.some((part) => part.kind === 'compaction' && part.status === 'failed');
}

export function extractVisibleText(parts: AssistantMessagePart[]): string {
  const textParts = parts.filter((part): part is AssistantTextPart => part.kind === 'text');
  if (textParts.length === 0) return '';
  return textParts[textParts.length - 1].text;
}
