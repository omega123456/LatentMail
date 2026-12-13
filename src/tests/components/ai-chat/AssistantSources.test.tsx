import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { getTime, parseISO, subYears } from 'date-fns';
import { describe, expect, it, vi } from 'vitest';
import { AssistantSources } from '@/components/ai-chat/AssistantSources';
import type { AiChatSource } from '@/lib/types/ipc';

const SOURCE_COUNT = 2;
const ACTIVATIONS = 3;
const YEARS_AGO = 2;
const REF_FIVE = 5;
const REF_TWELVE = 12;

const source = (overrides: Partial<AiChatSource> = {}): AiChatSource => ({
  reference: REF_FIVE,
  senderName: 'Dan Okonjo',
  senderAddress: 'dan@northgate.co',
  subject: 'Re: venue change for Thursday',
  sentAtMillis: getTime(new Date()),
  messageId: 'message-1',
  threadId: 'thread-1',
  ...overrides,
});

describe('AssistantSources', () => {
  it('renders nothing when the answer cited nothing valid', () => {
    const { container } = render(<AssistantSources sources={[]} onActivate={vi.fn()} />);
    expect(container).toBeEmptyDOMElement();
  });

  it('sorts cards by reference, shows Sources · N label, and activates on click or keyboard', async () => {
    const user = userEvent.setup();
    const onActivate = vi.fn();
    const first = source({ reference: REF_FIVE });
    const second = source({ reference: REF_TWELVE, messageId: 'message-2', senderName: '' });
    render(<AssistantSources sources={[second, first]} onActivate={onActivate} />);

    expect(screen.getByText('Sources · 2')).toBeInTheDocument();
    const cards = screen.getAllByRole('button');
    expect(cards).toHaveLength(SOURCE_COUNT);
    expect(cards[0]).toHaveTextContent('5');
    expect(cards[0]).toHaveTextContent('Dan Okonjo');
    expect(cards[1]).toHaveTextContent('12');
    expect(cards[1]).toHaveTextContent('dan@northgate.co');
    expect(screen.getAllByTitle('Re: venue change for Thursday')).toHaveLength(SOURCE_COUNT);

    await user.click(cards[0]);
    expect(onActivate).toHaveBeenCalledWith(first);
    cards[1].focus();
    await user.keyboard('{Enter}');
    await user.keyboard(' ');
    expect(onActivate).toHaveBeenCalledTimes(ACTIVATIONS);
  });

  it('adds the year to a date outside the current year', () => {
    const now = parseISO('2026-08-26T09:00:00.000Z');
    const older = getTime(subYears(now, YEARS_AGO));
    render(
      <AssistantSources
        sources={[
          source({ reference: 1, sentAtMillis: getTime(now) }),
          source({ reference: SOURCE_COUNT, sentAtMillis: older }),
        ]}
        onActivate={vi.fn()}
      />,
    );
    expect(screen.getAllByRole('button')[1]).toHaveTextContent('2024');
  });
});
