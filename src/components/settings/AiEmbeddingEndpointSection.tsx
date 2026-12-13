import { useState } from 'react';
import { invoke } from '@/lib/ipc/commands';
import { useAiConnectionQuery } from '@/lib/query/hooks';
import { SettingRow } from './SettingRow';
import { SettingsSubsection } from './SettingsSection';
import { SettingSwitch } from './primitives';
import { InlineConfirm } from './InlineConfirm';
import {
  ConnectionStatusBanner,
  EndpointSettingRows,
  TestConnectionButton,
} from './AiEndpointFields';

type AiEmbeddingEndpointSectionProps = {
  accountId: string;
  accountEmail: string;
  embeddingBaseUrl: string | null;
  hasEmbeddingApiKey: boolean;
  onChanged: () => void;
};

type SeparateEndpointState = 'off' | 'on' | 'confirmingRemoval';

function hasSavedOverride(props: AiEmbeddingEndpointSectionProps): boolean {
  return props.embeddingBaseUrl !== null || props.hasEmbeddingApiKey;
}

function useSeparateEndpointToggle(props: AiEmbeddingEndpointSectionProps) {
  const [state, setState] = useState<SeparateEndpointState>(hasSavedOverride(props) ? 'on' : 'off');
  const [error, setError] = useState<string | null>(null);

  const toggle = (checked: boolean) => {
    if (checked) {
      setState('on');
      return;
    }
    if (hasSavedOverride(props)) {
      setState('confirmingRemoval');
      return;
    }
    setState('off');
  };

  const remove = async () => {
    try {
      await invoke('clear_ai_embedding_endpoint', { accountId: props.accountId });
      setError(null);
      setState('off');
      props.onChanged();
    } catch (reason) {
      setError(String(reason));
      setState('on');
    }
  };

  const cancelRemoval = () => setState('on');

  return { state, error, toggle, remove, cancelRemoval };
}

export function AiEmbeddingEndpointSection(props: AiEmbeddingEndpointSectionProps) {
  const toggle = useSeparateEndpointToggle(props);
  const overrideSaved = props.embeddingBaseUrl !== null;
  const connection = useAiConnectionQuery(props.accountId, 'embedding', overrideSaved);
  const separate = toggle.state !== 'off';

  return (
    <SettingsSubsection
      title="Embedding endpoint"
      description="Indexing and semantic search use the connection above unless a separate endpoint is set."
      action={overrideSaved && <TestConnectionButton connection={connection} />}
    >
      {overrideSaved && <ConnectionStatusBanner connection={connection} />}
      <div className="flex flex-col">
        <SettingRow
          label="Separate endpoint"
          description="Send embedding requests to a different provider."
        >
          <SettingSwitch
            checked={separate}
            onChange={toggle.toggle}
            label={`Use a separate embedding endpoint for ${props.accountEmail}`}
          />
        </SettingRow>
        {toggle.state === 'confirmingRemoval' && (
          <InlineConfirm
            title="Use the shared endpoint for embeddings?"
            body="The embedding endpoint URL and its API key will be removed. Indexed messages are kept."
            action="Remove"
            onCancel={toggle.cancelRemoval}
            onConfirm={() => void toggle.remove()}
          />
        )}
        {toggle.error && (
          <p role="alert" className="text-settings-meta text-settings-error">
            {toggle.error}
          </p>
        )}
        {separate && (
          <EndpointSettingRows
            accountId={props.accountId}
            endpoint="embedding"
            baseUrl={props.embeddingBaseUrl}
            hasApiKey={props.hasEmbeddingApiKey}
            urlLabel="Embedding endpoint URL"
            apiKeyDescription="Optional. The shared key is never sent here."
            onChanged={props.onChanged}
          />
        )}
      </div>
    </SettingsSubsection>
  );
}
