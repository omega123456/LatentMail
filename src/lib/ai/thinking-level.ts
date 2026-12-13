import type { SelectOption } from '@/components/shared/Select';
import type { ThinkingLevel } from '@/lib/types/ipc';

export type ThinkingLevelOption = SelectOption<ThinkingLevel> & {
  description: string;
};

const THINKING_LEVEL_LABELS: Record<ThinkingLevel, string> = {
  none: 'None',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  xhigh: 'Extra high',
};

export const THINKING_LEVEL_OPTIONS: ThinkingLevelOption[] = [
  {
    value: 'none',
    label: THINKING_LEVEL_LABELS.none,
    description: 'Answers right away. Fastest.',
  },
  {
    value: 'low',
    label: THINKING_LEVEL_LABELS.low,
    description: 'Thinks briefly before answering.',
  },
  {
    value: 'medium',
    label: THINKING_LEVEL_LABELS.medium,
    description: 'Balances thinking and speed.',
  },
  {
    value: 'high',
    label: THINKING_LEVEL_LABELS.high,
    description: 'Thinks longer. Slower answers.',
  },
  {
    value: 'xhigh',
    label: THINKING_LEVEL_LABELS.xhigh,
    description: 'Thinks longest. Slowest answers.',
  },
];

export function thinkingLevelLabel(level: ThinkingLevel): string {
  return THINKING_LEVEL_LABELS[level];
}

export function chatThinkingOverride({
  choice,
  accountDefault,
}: {
  choice: ThinkingLevel;
  accountDefault: ThinkingLevel;
}): ThinkingLevel | undefined {
  if (choice === accountDefault) return undefined;
  return choice;
}
