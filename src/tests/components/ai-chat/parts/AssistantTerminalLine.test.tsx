import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AssistantTerminalLine } from '@/components/ai-chat/parts/AssistantTerminalLine';

it('renders nothing while streaming or complete, or when failure alert is suppressed', () => {
  const { container, rerender } = render(
    <AssistantTerminalLine outcome="streaming" errorKind={null} errorMessage={null} />,
  );
  expect(container).toBeEmptyDOMElement();

  rerender(<AssistantTerminalLine outcome="complete" errorKind={null} errorMessage={null} />);
  expect(container).toBeEmptyDOMElement();

  rerender(
    <AssistantTerminalLine
      outcome="failed"
      errorKind="contextExceeded"
      errorMessage={null}
      suppressFailureAlert
    />,
  );
  expect(container).toBeEmptyDOMElement();
});

it('renders stopped and round-limit neutral lines', () => {
  const { rerender } = render(
    <AssistantTerminalLine outcome="stopped" errorKind={null} errorMessage={null} />,
  );
  expect(screen.getByText('Stopped')).toBeInTheDocument();
  expect(screen.queryByRole('alert')).toBeNull();

  rerender(<AssistantTerminalLine outcome="roundLimit" errorKind={null} errorMessage={null} />);
  expect(
    screen.getByText('Stopped after 25 steps. Ask a narrower question to continue.'),
  ).toBeInTheDocument();
});

it('renders provider failure alert with mapped copy, start rejection fallback, and Try again action', async () => {
  const user = userEvent.setup();
  const onRetry = vi.fn();
  const { rerender } = render(
    <AssistantTerminalLine
      outcome="failed"
      errorKind="toolsUnsupported"
      errorMessage={null}
      onRetry={onRetry}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('This model does not support tool calling.');
  await user.click(screen.getByRole('button', { name: 'Try again' }));
  expect(onRetry).toHaveBeenCalledTimes(1);

  rerender(
    <AssistantTerminalLine
      outcome="failed"
      errorKind={null}
      errorMessage="Custom start rejection"
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('Custom start rejection');
});
