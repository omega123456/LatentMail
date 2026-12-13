import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { secondsToMilliseconds } from 'date-fns';
import { expect, it, vi } from 'vitest';
import { AssistantToolGroup } from '@/components/ai-chat/parts/AssistantToolGroup';
import type { AssistantToolCallPart } from '@/stores/assistant/parts';

const FOUR_CALLS = 4;
const TWO_SECONDS = 2;

function row(id: string, overrides: Partial<AssistantToolCallPart> = {}): AssistantToolCallPart {
  return {
    kind: 'toolCall',
    callId: id,
    round: 1,
    callsInRound: 1,
    tool: 'read_message',
    target: `Message ${id}`,
    input: { ref: 1 },
    status: 'done',
    count: null,
    preview: [],
    moreCount: 0,
    error: null,
    durationMillis: secondsToMilliseconds(TWO_SECONDS),
    catalogue: null,
    firstRun: false,
    ...overrides,
  };
}

it('shows running progress while calls are active and stays expanded even with >3 rows', () => {
  const rows = [
    row('1'),
    row('2'),
    row('3'),
    row('4', { status: 'running', durationMillis: null }),
  ];
  render(
    <AssistantToolGroup
      messageId="m1"
      groupKey="m1:round:1"
      rows={rows}
      messageStreaming={true}
      disclosureOverrides={{}}
      onToggle={vi.fn()}
    />,
  );
  const header = screen.getByRole('button', { name: /4 tool calls · 3 of 4 done/ });
  expect(header).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByRole('button', { name: /Reading email…/ })).toBeInTheDocument();
});

it('collapses at completion when >3 rows, keeps failed count, and respects user toggle override', async () => {
  const user = userEvent.setup();
  const onToggle = vi.fn();
  const rows = Array.from({ length: FOUR_CALLS }, (_unused, index) =>
    row(String(index + 1), index === 0 ? { status: 'failed', error: 'Boom' } : {}),
  );
  const { rerender } = render(
    <AssistantToolGroup
      messageId="m1"
      groupKey="m1:round:1"
      rows={rows}
      messageStreaming={false}
      disclosureOverrides={{}}
      onToggle={onToggle}
    />,
  );
  const header = screen.getByRole('button', { name: /4 tool calls · 1 failed/ });
  expect(header).toHaveAttribute('aria-expanded', 'false');
  expect(header).toHaveTextContent('2 s');

  await user.click(header);
  expect(onToggle).toHaveBeenCalledWith('m1:round:1', false);

  rerender(
    <AssistantToolGroup
      messageId="m1"
      groupKey="m1:round:1"
      rows={rows}
      messageStreaming={false}
      disclosureOverrides={{ 'm1:round:1': true }}
      onToggle={onToggle}
    />,
  );
  expect(screen.getByRole('button', { name: /4 tool calls · 1 failed/ })).toHaveAttribute(
    'aria-expanded',
    'true',
  );
  expect(screen.getByText('Boom')).toBeInTheDocument();
});
