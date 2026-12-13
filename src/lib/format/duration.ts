import {
  addMilliseconds,
  formatDuration,
  intervalToDuration,
  toDate,
  type FormatDistanceFn,
  type FormatDistanceToken,
} from 'date-fns';

const SHORT_UNIT_TEMPLATES: Partial<Record<FormatDistanceToken, string>> = {
  xHours: '{{count}} h',
  xMinutes: '{{count}} min',
  xSeconds: '{{count}} s',
};

const formatDistance: FormatDistanceFn = (token, count) => {
  const template = SHORT_UNIT_TEMPLATES[token];
  if (!template) return '';
  return template.replace('{{count}}', String(count));
};

const SHORT_DURATION_LOCALE = { formatDistance };

export function formatShortDuration(durationMillis: number): string {
  const epoch = toDate(0);
  const safeMillis = Math.max(0, durationMillis);
  const duration = intervalToDuration({
    start: epoch,
    end: addMilliseconds(epoch, safeMillis),
  });
  const formatted = formatDuration(duration, {
    format: ['hours', 'minutes', 'seconds'],
    locale: SHORT_DURATION_LOCALE,
  });
  return formatted.length > 0 ? formatted : '<1 s';
}
