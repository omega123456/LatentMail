import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { AssistantJumpToLatest } from '@/components/ai-chat/AssistantJumpToLatest';

describe('AssistantJumpToLatest', () => {
  it('renders the Jump to latest button and calls onClick', async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();
    render(<AssistantJumpToLatest onClick={onClick} />);
    await user.click(screen.getByRole('button', { name: 'Jump to latest' }));
    expect(onClick).toHaveBeenCalledTimes(1);
  });
});
