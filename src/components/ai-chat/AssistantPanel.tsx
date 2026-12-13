import { useCallback, useEffect, useRef } from 'react';
import { SquarePen, X } from 'lucide-react';
import {
  useAiConfigsQuery,
  useAiConnectionQuery,
  useAiIndexStatusesQuery,
  useConversationQuery,
} from '@/lib/query/hooks';
import type { AiChatSource, AiConfig, AiIndexStatus } from '@/lib/types/ipc';
import { isStreaming, useAssistantStore } from '@/stores/assistant';
import { useSelectionStore } from '@/stores/selection';
import { AssistantComposer } from './AssistantComposer';
import { AssistantEmptyState } from './AssistantEmptyState';
import { AssistantNotice } from './AssistantNotice';
import type { AssistantUnavailableCause, ConnectionRetry } from './AssistantNotice';
import { AssistantTranscript } from './AssistantTranscript';
import { ICON_SIZE } from '@/components/shared/icon-size';

const iconButtonClass =
  'grid size-9 shrink-0 cursor-pointer place-items-center rounded-full text-on-surface-variant hover:bg-surface-container focus-visible:outline-2 focus-visible:outline-primary dark:text-dark-on-surface-variant dark:hover:bg-dark-surface-container';

export function unavailableCause(
  config: AiConfig | undefined,
  reachable: boolean,
): AssistantUnavailableCause | null {
  if (!config?.enabled) return 'disabled';
  if (config.baseUrl === null) return 'noApiRoot';
  if (config.chatModel === null) return 'noChatModel';
  return reachable ? null : 'unreachable';
}

function AssistantHeader({
  available,
  onNewChat,
  onClose,
}: {
  available: boolean;
  onNewChat: () => void;
  onClose: () => void;
}) {
  return (
    <div className="flex h-11 shrink-0 items-center gap-1.5 border-b border-outline-variant pl-3.5 pr-2 dark:border-dark-outline-variant">
      <span className="flex-1 text-body-sm font-semibold">AI Assistant</span>
      {available && (
        <button
          type="button"
          aria-label="New chat"
          title="New chat"
          onClick={onNewChat}
          className={iconButtonClass}
        >
          <SquarePen aria-hidden="true" size={ICON_SIZE.base} />
        </button>
      )}
      <button
        type="button"
        aria-label="Close panel"
        title="Close panel"
        onClick={onClose}
        className={iconButtonClass}
      >
        <X aria-hidden="true" size={ICON_SIZE.base} />
      </button>
    </div>
  );
}

function AssistantBody({
  messages,
  available,
  indexStatus,
  hasOpenThread,
  openThreadHasAttachments,
  onSelectPrompt,
  onSourceActivate,
  onRetry,
  onOpenAiSettings,
}: {
  messages: ReturnType<typeof useAssistantStore.getState>['messages'];
  available: boolean;
  indexStatus: AiIndexStatus | undefined;
  hasOpenThread: boolean;
  openThreadHasAttachments: boolean;
  onSelectPrompt: (prompt: string) => void;
  onSourceActivate: (source: AiChatSource) => void;
  onRetry: (question: string) => void;
  onOpenAiSettings: () => void;
}) {
  if (messages.length > 0) {
    return (
      <AssistantTranscript
        messages={messages}
        onSourceActivate={onSourceActivate}
        onRetry={onRetry}
      />
    );
  }
  return (
    <div className="min-h-0 flex-1 overflow-y-auto p-3.5">
      {available && (
        <AssistantEmptyState
          indexStatus={indexStatus}
          hasOpenThread={hasOpenThread}
          openThreadHasAttachments={openThreadHasAttachments}
          onSelect={onSelectPrompt}
          onOpenAiSettings={onOpenAiSettings}
        />
      )}
    </div>
  );
}

function useEscapeStopOrClose(
  containerRef: React.RefObject<HTMLElement | null>,
  onClose: () => void,
) {
  useEffect(() => {
    const node = containerRef.current;
    if (node === null) return;
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      const state = useAssistantStore.getState();
      if (isStreaming(state.messages)) {
        state.stop();
        return;
      }
      onClose();
    };
    node.addEventListener('keydown', onEscape);
    return () => node.removeEventListener('keydown', onEscape);
  }, [containerRef, onClose]);
}

type NoticeState = {
  cause: AssistantUnavailableCause | null;
  config: AiConfig | undefined;
  connection: ConnectionRetry;
};

function AssistantNoticeBanner({
  notice,
  onOpenSettings,
}: {
  notice: NoticeState;
  onOpenSettings: () => void;
}) {
  if (notice.cause === null) return null;
  return (
    <div className="p-3.5">
      <AssistantNotice
        cause={notice.cause}
        accountEmail={notice.config?.email ?? ''}
        endpoint={notice.config?.baseUrl ?? null}
        connection={notice.connection}
        onOpenSettings={onOpenSettings}
      />
    </div>
  );
}

function useAssistantPanelContext(accountId: string) {
  const configs = useAiConfigsQuery();
  const statuses = useAiIndexStatusesQuery();
  const connection = useAiConnectionQuery(accountId, 'shared');
  const activeThreadId = useSelectionStore((selection) => selection.activeThreadId);
  const conversation = useConversationQuery(accountId, activeThreadId);
  const config = configs.data?.find((entry) => entry.accountId === accountId);
  const status = statuses.data?.find((entry) => entry.accountId === accountId);
  const cause = unavailableCause(config, !connection.isError);
  const openThreadHasAttachments =
    conversation.data?.messages.some((message) => message.hasAttachments) ?? false;
  const notice: NoticeState = {
    cause: cause,
    config: config,
    connection: { retrying: connection.isFetching, retry: () => void connection.refetch() },
  };
  return { config, status, cause, activeThreadId, openThreadHasAttachments, notice };
}

export function AssistantPanel({
  accountId,
  onClose,
  onOpenAiSettings,
}: {
  accountId: string;
  onClose: () => void;
  onOpenAiSettings: () => void;
}) {
  const { config, status, cause, activeThreadId, openThreadHasAttachments, notice } =
    useAssistantPanelContext(accountId);
  const messages = useAssistantStore((assistant) => assistant.messages);
  const selectAccount = useAssistantStore((assistant) => assistant.selectAccount);
  const newChat = useAssistantStore((assistant) => assistant.newChat);
  const ask = useAssistantStore((assistant) => assistant.ask);
  const retry = useAssistantStore((assistant) => assistant.retry);
  const prompt = useRef<HTMLTextAreaElement>(null);
  const container = useRef<HTMLElement>(null);
  const available = cause === null;

  useEffect(() => {
    selectAccount(accountId);
  }, [accountId, selectAccount]);
  useEffect(() => {
    prompt.current?.focus();
  }, [cause]);
  useEscapeStopOrClose(container, onClose);

  const openSource = useCallback((source: AiChatSource) => {
    useSelectionStore.getState().setActiveThreadId(source.threadId);
  }, []);

  return (
    <section
      ref={container}
      aria-label="AI assistant"
      className="@container flex min-h-0 min-w-0 flex-col bg-surface-container-lowest dark:bg-dark-surface-container-lowest"
    >
      <AssistantHeader available={available} onNewChat={newChat} onClose={onClose} />
      <AssistantNoticeBanner notice={notice} onOpenSettings={onOpenAiSettings} />
      <AssistantBody
        messages={messages}
        available={available}
        indexStatus={status}
        hasOpenThread={activeThreadId !== null}
        openThreadHasAttachments={openThreadHasAttachments}
        onSelectPrompt={ask}
        onSourceActivate={openSource}
        onRetry={retry}
        onOpenAiSettings={onOpenAiSettings}
      />
      {available && config && (
        <AssistantComposer inputRef={prompt} defaultThinking={config.thinkingEnabled} />
      )}
    </section>
  );
}
