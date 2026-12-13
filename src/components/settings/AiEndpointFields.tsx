import { useState } from 'react';
import { TextInput } from '@/components/shared/TextInput';
import { invoke } from '@/lib/ipc/commands';
import type { useAiConnectionQuery } from '@/lib/query/hooks';
import type { AiEndpoint } from '@/lib/types/ipc';
import { SettingRow } from './SettingRow';
import { AiStatusCard } from './AiStatusCard';
import { ApiKeyField } from './ApiKeyField';
import { aiFieldSaveButton, settingsButton, settingsQuietButton } from './styles';

type ConnectionQuery = ReturnType<typeof useAiConnectionQuery>;

export function ConnectionStatusBanner({ connection }: { connection: ConnectionQuery }) {
  const retry = () => void connection.refetch();
  return (
    <div aria-live="polite">
      {connection.isFetching && <AiStatusCard pip="busy" spinner title="Testing connection" />}
      {!connection.isFetching && connection.isSuccess && (
        <AiStatusCard
          tone="success"
          pip="success"
          title="Connected"
          detail={`${connection.data.toLocaleString()} models available`}
        />
      )}
      {!connection.isFetching && connection.isError && (
        <AiStatusCard
          tone="error"
          pip="error"
          title="Could not reach the endpoint"
          detail={String(connection.error)}
          action={
            <button type="button" onClick={retry} className={`shrink-0 ${settingsQuietButton}`}>
              Retry
            </button>
          }
        />
      )}
    </div>
  );
}

export function TestConnectionButton({ connection }: { connection: ConnectionQuery }) {
  return (
    <button
      type="button"
      onClick={() => void connection.refetch()}
      disabled={connection.isFetching}
      className={`shrink-0 ${settingsButton} disabled:cursor-not-allowed disabled:opacity-60`}
    >
      {connection.isFetching ? 'Testing…' : 'Test connection'}
    </button>
  );
}

function EndpointUrlField({
  label,
  draft,
  error,
  onChange,
  onSave,
}: {
  label: string;
  draft: string;
  error: string | null;
  onChange: (value: string) => void;
  onSave: () => void;
}) {
  return (
    <div className="flex flex-col items-end gap-1">
      <div className="flex items-center gap-2.5">
        <TextInput
          aria-label={label}
          value={draft}
          onChange={(event) => onChange(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter') onSave();
          }}
          className="w-ai-field"
        />
        <span className="flex w-ai-action justify-end gap-2">
          <button type="button" onClick={onSave} className={aiFieldSaveButton}>
            Save
          </button>
        </span>
      </div>
      {error && (
        <span role="alert" className="text-settings-meta text-settings-error">
          {error}
        </span>
      )}
    </div>
  );
}

type EndpointSettingRowsProps = {
  accountId: string;
  endpoint: AiEndpoint;
  baseUrl: string | null;
  hasApiKey: boolean;
  urlLabel: string;
  apiKeyDescription: string;
  onChanged: () => void;
};

export function EndpointSettingRows({
  accountId,
  endpoint,
  baseUrl,
  hasApiKey,
  urlLabel,
  apiKeyDescription,
  onChanged,
}: EndpointSettingRowsProps) {
  const [draft, setDraft] = useState(baseUrl ?? '');
  const [error, setError] = useState<string | null>(null);

  const save = async () => {
    try {
      await invoke('set_ai_base_url', { accountId: accountId, endpoint: endpoint, baseUrl: draft });
      setError(null);
      onChanged();
    } catch (reason) {
      setError(String(reason));
    }
  };

  return (
    <div className="flex flex-col">
      <SettingRow label={urlLabel} description="Base URL including its version path.">
        <EndpointUrlField
          label={urlLabel}
          draft={draft}
          error={error}
          onChange={setDraft}
          onSave={() => void save()}
        />
      </SettingRow>
      <SettingRow label="API key" description={apiKeyDescription}>
        <ApiKeyField
          accountId={accountId}
          endpoint={endpoint}
          hasKey={hasApiKey}
          onChanged={onChanged}
        />
      </SettingRow>
    </div>
  );
}
