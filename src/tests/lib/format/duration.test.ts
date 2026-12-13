import { hoursToMilliseconds, minutesToMilliseconds, secondsToMilliseconds } from 'date-fns';
import { describe, expect, it } from 'vitest';
import { formatShortDuration } from '@/lib/format/duration';

const SUB_SECOND_MS = 450;
const NEAR_SECOND_MS = 999;
const SIX_SECONDS = 6;
const FOUR_SECONDS = 4;

describe('formatShortDuration', () => {
  it('formats sub-second and zero durations as <1 s', () => {
    expect(formatShortDuration(0)).toBe('<1 s');
    expect(formatShortDuration(-SUB_SECOND_MS)).toBe('<1 s');
    expect(formatShortDuration(SUB_SECOND_MS)).toBe('<1 s');
    expect(formatShortDuration(NEAR_SECOND_MS)).toBe('<1 s');
  });

  it('formats whole seconds, minutes, and hours in short units', () => {
    expect(formatShortDuration(secondsToMilliseconds(1))).toBe('1 s');
    expect(formatShortDuration(secondsToMilliseconds(SIX_SECONDS))).toBe('6 s');
    expect(
      formatShortDuration(minutesToMilliseconds(1) + secondsToMilliseconds(FOUR_SECONDS)),
    ).toBe('1 min 4 s');
    expect(formatShortDuration(minutesToMilliseconds(1))).toBe('1 min');
    expect(
      formatShortDuration(
        hoursToMilliseconds(1) + minutesToMilliseconds(1) + secondsToMilliseconds(1),
      ),
    ).toBe('1 h 1 min 1 s');
  });
});
