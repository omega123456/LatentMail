import { expect, it } from 'vitest';
import {
  AI_ERROR_COPY,
  catalogueRowCopy,
  formatToolCount,
  toolHumanName,
  toolInputQualifier,
  toolPresentation,
  toolStatusLabel,
} from '@/lib/ai/tool-presentation';

const NINE_TOOLS = 9;
const FOURTEEN_RESULTS = 14;
const SECOND_PAGE_OFFSET = 10;

it('maps every known tool to its approved labels, count unit, and human name', () => {
  expect(toolStatusLabel('search_messages', 'running')).toBe('Searching mail…');
  expect(toolStatusLabel('search_messages', 'done')).toBe('Searched mail');
  expect(toolStatusLabel('search_messages', 'failed')).toBe("Couldn't search mail");
  expect(toolStatusLabel('search_messages', 'stopped')).toBe('Stopped');
  expect(toolStatusLabel('search_messages', 'notFinished')).toBe('Not finished');

  expect(formatToolCount('lookup_contacts', 1)).toBe('1 person');
  expect(formatToolCount('lookup_contacts', FOURTEEN_RESULTS)).toBe('14 people');
  expect(formatToolCount('read_message', 1)).toBeNull();
  expect(formatToolCount('search_messages', null)).toBeNull();

  expect(toolStatusLabel('current_context', 'running')).toBe('Checking the time…');
  expect(toolStatusLabel('current_context', 'done')).toBe('Checked the time');
  expect(toolStatusLabel('current_context', 'failed')).toBe("Couldn't check the time");
  expect(formatToolCount('current_context', null)).toBeNull();
  expect(toolHumanName('current_context')).toBe('Check the time');

  expect(toolHumanName('semantic_search')).toBe('Search by meaning');
  expect(toolHumanName('read_attachment')).toBe('Read attachment');
  expect(toolPresentation('unknown_tool').done).toBe('Ran tool');
  expect(toolHumanName('unknown_tool')).toBe('unknown tool');
});

it('formats catalogue row copy for first run, unchanged re-check, updated set, and failures', () => {
  expect(
    catalogueRowCopy({ status: 'running', firstRun: true, count: null, catalogue: null }).verb,
  ).toBe('Loading tools…');
  expect(
    catalogueRowCopy({ status: 'running', firstRun: false, count: null, catalogue: null }).verb,
  ).toBe('Checking tools…');
  expect(
    catalogueRowCopy({ status: 'failed', firstRun: true, count: null, catalogue: null }).verb,
  ).toBe("Couldn't load tools");
  expect(
    catalogueRowCopy({ status: 'stopped', firstRun: true, count: null, catalogue: null }).verb,
  ).toBe('Stopped');
  expect(
    catalogueRowCopy({ status: 'notFinished', firstRun: true, count: null, catalogue: null }).verb,
  ).toBe('Not finished');

  expect(
    catalogueRowCopy({
      status: 'done',
      firstRun: true,
      count: NINE_TOOLS,
      catalogue: { toolNames: [], added: [], removed: [], firstRun: true },
    }),
  ).toEqual({ verb: 'Loaded 9 tools', argument: null, countLabel: null });

  expect(
    catalogueRowCopy({
      status: 'done',
      firstRun: false,
      count: NINE_TOOLS,
      catalogue: { toolNames: [], added: [], removed: [], firstRun: false },
    }),
  ).toEqual({ verb: 'Checked tools · 9 available', argument: null, countLabel: null });

  expect(
    catalogueRowCopy({
      status: 'done',
      firstRun: false,
      count: NINE_TOOLS,
      catalogue: {
        toolNames: [],
        added: ['semantic_search'],
        removed: ['old_tool'],
        firstRun: false,
      },
    }),
  ).toEqual({
    verb: 'Tools updated',
    argument: 'semantic search added, old tool removed',
    countLabel: '9 tools',
  });
});

it('provides human copy for every provider error kind', () => {
  expect(AI_ERROR_COPY.toolsUnsupported).toContain('tool calling');
  expect(AI_ERROR_COPY.contextExceeded).toContain('context window');
  expect(AI_ERROR_COPY.reasoningBudget).toContain('Thinking');
});

it('qualifies search rows by oldest-first order and page offset only', () => {
  expect(toolInputQualifier('search_messages', { query: 'invoice' })).toBeNull();
  expect(
    toolInputQualifier('search_messages', { query: 'invoice', sort: 'newest', offset: 0 }),
  ).toBeNull();
  expect(toolInputQualifier('search_messages', { sort: 'oldest' })).toBe('oldest first');
  expect(toolInputQualifier('search_messages', { offset: SECOND_PAGE_OFFSET })).toBe('from #11');
  expect(
    toolInputQualifier('search_messages', { sort: 'oldest', offset: SECOND_PAGE_OFFSET }),
  ).toBe('oldest first · from #11');
  expect(toolInputQualifier('search_messages', { offset: '10' })).toBeNull();
  expect(
    toolInputQualifier('read_message', { sort: 'oldest', offset: SECOND_PAGE_OFFSET }),
  ).toBeNull();
});
