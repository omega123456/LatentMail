import type { LucideIcon } from 'lucide-react';
import {
  Clock,
  Contact,
  Inbox,
  Mail,
  MailOpen,
  Mails,
  Paperclip,
  ScanSearch,
  Search,
  Tags,
  Wrench,
} from 'lucide-react';
import { formatCount } from '@/lib/format/strings';
import type { AiChatCatalogue, AiChatErrorKind } from '@/lib/types/ipc';

export type ToolTargetStyle = 'plain' | 'code' | 'semanticFilter';

export const TOOL_TEXT_SEPARATOR = ' · ';

export type ToolPresentation = {
  icon: LucideIcon;
  running: string;
  done: string;
  failed: string;
  countUnit: { singular: string; plural: string } | null;
  humanName: string;
  targetStyle: ToolTargetStyle;
};

const TOOL_PRESENTATION: Record<string, ToolPresentation> = {
  list_tools: {
    icon: Wrench,
    running: 'Loading tools…',
    done: 'Loaded tools',
    failed: "Couldn't load tools",
    countUnit: { singular: 'tool', plural: 'tools' },
    humanName: 'List tools',
    targetStyle: 'plain',
  },
  current_context: {
    icon: Clock,
    running: 'Checking the time…',
    done: 'Checked the time',
    failed: "Couldn't check the time",
    countUnit: null,
    humanName: 'Check the time',
    targetStyle: 'plain',
  },
  current_view: {
    icon: MailOpen,
    running: 'Checking the open email…',
    done: 'Checked the open email',
    failed: "Couldn't check the open email",
    countUnit: { singular: 'message', plural: 'messages' },
    humanName: 'Check the open email',
    targetStyle: 'plain',
  },
  mailbox_overview: {
    icon: Inbox,
    running: 'Reading mailbox overview…',
    done: 'Read mailbox overview',
    failed: "Couldn't read mailbox overview",
    countUnit: null,
    humanName: 'Mailbox overview',
    targetStyle: 'plain',
  },
  list_labels: {
    icon: Tags,
    running: 'Listing labels…',
    done: 'Listed labels',
    failed: "Couldn't list labels",
    countUnit: { singular: 'label', plural: 'labels' },
    humanName: 'List labels',
    targetStyle: 'plain',
  },
  lookup_contacts: {
    icon: Contact,
    running: 'Looking up contacts…',
    done: 'Looked up contacts',
    failed: "Couldn't look up contacts",
    countUnit: { singular: 'person', plural: 'people' },
    humanName: 'Look up contacts',
    targetStyle: 'plain',
  },
  search_messages: {
    icon: Search,
    running: 'Searching mail…',
    done: 'Searched mail',
    failed: "Couldn't search mail",
    countUnit: { singular: 'result', plural: 'results' },
    humanName: 'Search mail',
    targetStyle: 'code',
  },
  semantic_search: {
    icon: ScanSearch,
    running: 'Searching by meaning…',
    done: 'Searched by meaning',
    failed: "Couldn't search by meaning",
    countUnit: { singular: 'result', plural: 'results' },
    humanName: 'Search by meaning',
    targetStyle: 'semanticFilter',
  },
  read_message: {
    icon: Mail,
    running: 'Reading email…',
    done: 'Read email',
    failed: "Couldn't read email",
    countUnit: null,
    humanName: 'Read email',
    targetStyle: 'plain',
  },
  read_thread: {
    icon: Mails,
    running: 'Reading thread…',
    done: 'Read thread',
    failed: "Couldn't read thread",
    countUnit: { singular: 'message', plural: 'messages' },
    humanName: 'Read thread',
    targetStyle: 'plain',
  },
  read_attachment: {
    icon: Paperclip,
    running: 'Reading attachment…',
    done: 'Read attachment',
    failed: "Couldn't read attachment",
    countUnit: null,
    humanName: 'Read attachment',
    targetStyle: 'plain',
  },
};

export const AI_ERROR_COPY: Record<AiChatErrorKind, string> = {
  providerUnreachable:
    'The AI provider stopped responding. Check that it is running, then try again.',
  authentication: 'The provider rejected the API key. Update it in AI settings.',
  rateLimited: 'The provider is rate limiting requests. Wait a moment, then try again.',
  toolsUnsupported:
    'This model does not support tool calling. Choose a different chat model in AI settings.',
  contextExceeded:
    "This conversation is too long for the model's context window. Start a new chat or raise the context window in AI settings.",
  reasoningBudget:
    'The model ran out of tokens while thinking. Turn Thinking off or raise the context window.',
  providerError: 'The provider returned an error. Try again.',
  invalidResponse: 'The provider returned an error. Try again.',
};

const STOPPED_LABEL = 'Stopped';
const NOT_FINISHED_LABEL = 'Not finished';

export type ToolStatusKind = 'running' | 'done' | 'failed' | 'stopped' | 'notFinished';

export function toolPresentation(tool: string): ToolPresentation {
  return (
    TOOL_PRESENTATION[tool] ?? {
      icon: Wrench,
      running: 'Running tool…',
      done: 'Ran tool',
      failed: "Couldn't run tool",
      countUnit: null,
      humanName: tool.replaceAll('_', ' '),
      targetStyle: 'plain',
    }
  );
}

export function toolStatusLabel(tool: string, status: ToolStatusKind): string {
  const presentation = toolPresentation(tool);
  const byStatus: Record<ToolStatusKind, string> = {
    running: presentation.running,
    done: presentation.done,
    failed: presentation.failed,
    stopped: STOPPED_LABEL,
    notFinished: NOT_FINISHED_LABEL,
  };
  return byStatus[status];
}

export function toolHumanName(tool: string): string {
  return toolPresentation(tool).humanName;
}

export function formatToolCount(tool: string, count: number | null): string | null {
  if (count === null) return null;
  const unit = toolPresentation(tool).countUnit;
  if (unit === null) return null;
  return formatCount(count, unit.singular, unit.plural);
}

type ToolInput = Record<string, unknown>;
type ToolInputQualifier = (input: ToolInput) => string | null;

const OLDEST_SORT = 'oldest';
const OLDEST_FIRST_LABEL = 'oldest first';

function isPositiveNumber(value: unknown): value is number {
  return typeof value === 'number' && value > 0;
}

function searchSortQualifier(input: ToolInput): string | null {
  return input.sort === OLDEST_SORT ? OLDEST_FIRST_LABEL : null;
}

function searchOffsetQualifier(input: ToolInput): string | null {
  const offset = input.offset;
  if (!isPositiveNumber(offset)) return null;
  const firstShownPosition = offset + 1;
  return `from #${firstShownPosition}`;
}

const TOOL_INPUT_QUALIFIERS: Record<string, ToolInputQualifier[]> = {
  search_messages: [searchSortQualifier, searchOffsetQualifier],
};

function isPresent(text: string | null): text is string {
  return text !== null;
}

export function toolInputQualifier(tool: string, input: ToolInput): string | null {
  const qualifiers = TOOL_INPUT_QUALIFIERS[tool] ?? [];
  const labels = qualifiers.map((qualifier) => qualifier(input)).filter(isPresent);
  if (labels.length === 0) return null;
  return labels.join(TOOL_TEXT_SEPARATOR);
}

function formatCatalogueChangeNames(names: string[]): string {
  return names.map((name) => name.replaceAll('_', ' ')).join(', ');
}

export type CatalogueRowCopy = {
  verb: string;
  argument: string | null;
  countLabel: string | null;
};

function catalogueChangeArgument(catalogue: AiChatCatalogue): string {
  const parts: string[] = [];
  if (catalogue.added.length > 0) {
    parts.push(`${formatCatalogueChangeNames(catalogue.added)} added`);
  }
  if (catalogue.removed.length > 0) {
    parts.push(`${formatCatalogueChangeNames(catalogue.removed)} removed`);
  }
  return parts.join(', ');
}

const CATALOGUE_NON_DONE_VERBS: Partial<Record<ToolStatusKind, string>> = {
  failed: "Couldn't load tools",
  stopped: STOPPED_LABEL,
  notFinished: NOT_FINISHED_LABEL,
};

function hasCatalogueChanges(catalogue: AiChatCatalogue | null): catalogue is AiChatCatalogue {
  if (catalogue === null) return false;
  return catalogue.added.length > 0 || catalogue.removed.length > 0;
}

function catalogueDoneCopy(
  firstRun: boolean,
  count: number | null,
  catalogue: AiChatCatalogue | null,
): CatalogueRowCopy {
  const total = count ?? catalogue?.toolNames.length ?? 0;
  if (catalogue?.firstRun ?? firstRun) {
    return {
      verb: `Loaded ${formatCount(total, 'tool', 'tools')}`,
      argument: null,
      countLabel: null,
    };
  }
  if (hasCatalogueChanges(catalogue)) {
    return {
      verb: 'Tools updated',
      argument: catalogueChangeArgument(catalogue),
      countLabel: formatCount(total, 'tool', 'tools'),
    };
  }
  return {
    verb: `Checked tools · ${total} available`,
    argument: null,
    countLabel: null,
  };
}

export function catalogueRowCopy(input: {
  status: ToolStatusKind;
  firstRun: boolean;
  count: number | null;
  catalogue: AiChatCatalogue | null;
}): CatalogueRowCopy {
  if (input.status === 'running') {
    return {
      verb: input.firstRun ? 'Loading tools…' : 'Checking tools…',
      argument: null,
      countLabel: null,
    };
  }
  const nonDoneVerb = CATALOGUE_NON_DONE_VERBS[input.status];
  if (nonDoneVerb !== undefined) {
    return { verb: nonDoneVerb, argument: null, countLabel: null };
  }
  return catalogueDoneCopy(input.firstRun, input.count, input.catalogue);
}
