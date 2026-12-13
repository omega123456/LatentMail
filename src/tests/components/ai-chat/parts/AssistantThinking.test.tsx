import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { secondsToMilliseconds } from 'date-fns';
import { expect, it, vi } from 'vitest';
import { AssistantThinking } from '@/components/ai-chat/parts/AssistantThinking';
import type { AssistantThinkingPart } from '@/stores/assistant/parts';

const THREE_SECONDS = 3;
const SCROLL_HEIGHT = 400;
const CLIENT_HEIGHT = 160;

function thinkingPart(overrides: Partial<AssistantThinkingPart> = {}): AssistantThinkingPart {
  return {
    kind: 'thinking',
    partId: 'th-1',
    round: 1,
    text: 'Check open thread first.',
    finished: false,
    durationMillis: null,
    returned: true,
    ...overrides,
  };
}

it('stays expanded while streaming and auto-collapses once the next part starts unless focused', async () => {
  const user = userEvent.setup();
  const onToggle = vi.fn();
  const { rerender } = render(
    <AssistantThinking
      part={thinkingPart()}
      disclosureKey="k"
      hasNextPart={false}
      messageStreaming={true}
      expandedOverride={undefined}
      onToggle={onToggle}
    />,
  );
  expect(screen.getByRole('button', { name: 'Thinking…' })).toHaveAttribute(
    'aria-expanded',
    'true',
  );
  const body = screen.getByRole('textbox', { name: 'Thinking' });
  expect(body).toHaveTextContent('Check open thread first.');

  Object.defineProperty(body, 'scrollHeight', { configurable: true, value: SCROLL_HEIGHT });
  Object.defineProperty(body, 'clientHeight', { configurable: true, value: CLIENT_HEIGHT });
  fireEvent.scroll(body, { target: { scrollTop: 0 } });
  act(() => {
    body.focus();
  });

  rerender(
    <AssistantThinking
      part={thinkingPart({
        finished: true,
        durationMillis: secondsToMilliseconds(THREE_SECONDS),
      })}
      disclosureKey="k"
      hasNextPart={true}
      messageStreaming={true}
      expandedOverride={undefined}
      onToggle={onToggle}
    />,
  );
  expect(screen.getByRole('button', { name: 'Thought for 3 s' })).toHaveAttribute(
    'aria-expanded',
    'true',
  );

  fireEvent.blur(body);
  expect(screen.getByRole('button', { name: 'Thought for 3 s' })).toHaveAttribute(
    'aria-expanded',
    'false',
  );

  await user.click(screen.getByRole('button', { name: 'Thought for 3 s' }));
  expect(onToggle).toHaveBeenCalledWith('k', false);
});

it('renders a non-interactive notice without a chevron when the model did not return thinking', () => {
  render(
    <AssistantThinking
      part={thinkingPart({
        text: '',
        finished: true,
        durationMillis: secondsToMilliseconds(THREE_SECONDS),
        returned: false,
      })}
      disclosureKey="k"
      hasNextPart={true}
      messageStreaming={false}
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.queryByRole('button')).toBeNull();
  expect(screen.getByText('Thought for 3 s')).toBeInTheDocument();
  expect(screen.getByText('The model did not return its thinking.')).toBeInTheDocument();
});
