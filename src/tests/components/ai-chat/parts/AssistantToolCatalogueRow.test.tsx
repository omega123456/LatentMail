import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AssistantToolCatalogueRow } from '@/components/ai-chat/parts/AssistantToolCatalogueRow';
import type { AssistantToolCallPart } from '@/stores/assistant/parts';

const NINE_TOOLS = 9;
const FAST_MS = 50;

function cataloguePart(overrides: Partial<AssistantToolCallPart> = {}): AssistantToolCallPart {
  return {
    kind: 'toolCall',
    callId: 'call-0',
    round: 0,
    callsInRound: 1,
    tool: 'list_tools',
    target: null,
    input: {},
    status: 'done',
    count: NINE_TOOLS,
    preview: [],
    moreCount: 0,
    error: null,
    durationMillis: FAST_MS,
    catalogue: {
      toolNames: ['search_messages', 'semantic_search'],
      added: ['semantic_search'],
      removed: [],
      firstRun: false,
    },
    firstRun: false,
    ...overrides,
  };
}

it('shows updated tools with NEW badge on added tools when expanded', async () => {
  const user = userEvent.setup();
  const onToggle = vi.fn();
  render(
    <AssistantToolCatalogueRow
      part={cataloguePart()}
      disclosureKey="msg:call:call-0"
      expandedOverride={true}
      onToggle={onToggle}
    />,
  );
  const button = screen.getByRole('button', { name: /Tools updated/ });
  expect(button).toHaveTextContent('semantic search added');
  expect(button).toHaveTextContent('9 tools');
  expect(button).toHaveTextContent('<1 s');
  expect(screen.getByText('Search mail')).toBeInTheDocument();
  expect(screen.getByText('Search by meaning')).toBeInTheDocument();
  expect(screen.getByText('new')).toBeInTheDocument();

  await user.click(button);
  expect(onToggle).toHaveBeenCalledWith('msg:call:call-0', true);
});

it('renders first-run loading, first-run done, and failure states', () => {
  const { rerender } = render(
    <AssistantToolCatalogueRow
      part={cataloguePart({
        status: 'running',
        firstRun: true,
        catalogue: null,
        durationMillis: null,
      })}
      disclosureKey="k"
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByRole('button')).toHaveTextContent('Loading tools…');

  rerender(
    <AssistantToolCatalogueRow
      part={cataloguePart({
        firstRun: true,
        catalogue: { toolNames: ['search_messages'], added: [], removed: [], firstRun: true },
      })}
      disclosureKey="k"
      expandedOverride={false}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByRole('button')).toHaveTextContent('Loaded 9 tools');

  rerender(
    <AssistantToolCatalogueRow
      part={cataloguePart({
        status: 'failed',
        error: 'Could not read tool catalogue.',
        catalogue: null,
      })}
      disclosureKey="k"
      expandedOverride={undefined}
      onToggle={vi.fn()}
    />,
  );
  expect(screen.getByRole('button')).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByText('Could not read tool catalogue.')).toBeInTheDocument();
});
