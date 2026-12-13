import type { ReactNode } from 'react';

export type AssistantUnavailableCause = 'disabled' | 'noApiRoot' | 'noChatModel' | 'unreachable';

export type ConnectionRetry = {
  retrying: boolean;
  retry: () => void;
};

type NoticeContext = {
  accountEmail: string;
  endpoint: string | null;
};

type NoticeActions = {
  connection: ConnectionRetry;
  onOpenSettings: () => void;
};

const title: Record<AssistantUnavailableCause, string> = {
  disabled: 'AI is turned off for this account',
  noApiRoot: 'No API root saved',
  noChatModel: 'No chat model selected',
  unreachable: 'Cannot reach the provider',
};

const noticeActionClass =
  'cursor-pointer justify-self-start text-label-md font-semibold tracking-normal text-primary focus-visible:outline-2 focus-visible:outline-primary disabled:cursor-not-allowed disabled:opacity-60 dark:text-dark-primary';

function endpointHost(endpoint: string | null) {
  if (endpoint === null) return 'the provider';
  try {
    return new URL(endpoint).host;
  } catch {
    return endpoint;
  }
}

const DESCRIPTION_BY_CAUSE: Record<AssistantUnavailableCause, (context: NoticeContext) => string> =
  {
    disabled: ({ accountEmail }) =>
      `Turn it on for ${accountEmail} to ask questions about this mailbox.`,
    noApiRoot: () => 'Save the address of an OpenAI-compatible endpoint for this account.',
    noChatModel: () => 'Choose a chat model for this account before asking a question.',
    unreachable: ({ endpoint }) =>
      `The last check to ${endpointHost(endpoint)} failed. Answers are unavailable until it responds.`,
  };

function OpenSettingsAction({ onOpenSettings }: NoticeActions) {
  return (
    <button type="button" onClick={onOpenSettings} className={noticeActionClass}>
      Open AI settings
    </button>
  );
}

function RetryConnectionAction({ connection }: NoticeActions) {
  return (
    <button
      type="button"
      onClick={connection.retry}
      disabled={connection.retrying}
      className={noticeActionClass}
    >
      {connection.retrying ? 'Retrying…' : 'Retry'}
    </button>
  );
}

const ACTION_BY_CAUSE: Record<AssistantUnavailableCause, (actions: NoticeActions) => ReactNode> = {
  disabled: OpenSettingsAction,
  noApiRoot: OpenSettingsAction,
  noChatModel: OpenSettingsAction,
  unreachable: RetryConnectionAction,
};

export function AssistantNotice({
  cause,
  accountEmail,
  endpoint,
  connection,
  onOpenSettings,
}: {
  cause: AssistantUnavailableCause;
  accountEmail: string;
  endpoint: string | null;
  connection: ConnectionRetry;
  onOpenSettings: () => void;
}) {
  const Action = ACTION_BY_CAUSE[cause];
  return (
    <div className="relative grid gap-1 overflow-hidden rounded-control border border-outline-variant bg-surface-container-low px-3 py-2.5 dark:border-dark-outline-variant dark:bg-dark-surface-container-low">
      <span
        aria-hidden="true"
        className={`absolute inset-y-0 left-0 w-accent-border ${
          cause === 'unreachable'
            ? 'bg-error dark:bg-dark-error'
            : 'bg-primary dark:bg-dark-primary'
        }`}
      />
      <span className="text-body-sm font-semibold">{title[cause]}</span>
      <span className="text-label-md font-normal tracking-normal text-on-surface-variant dark:text-dark-on-surface-variant">
        {DESCRIPTION_BY_CAUSE[cause]({ accountEmail, endpoint })}
      </span>
      <Action connection={connection} onOpenSettings={onOpenSettings} />
    </div>
  );
}
