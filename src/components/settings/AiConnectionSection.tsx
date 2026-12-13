import { useAiConnectionQuery } from '@/lib/query/hooks';
import { SettingsSubsection } from './SettingsSection';
import {
  ConnectionStatusBanner,
  EndpointSettingRows,
  TestConnectionButton,
} from './AiEndpointFields';

type AiConnectionSectionProps = {
  accountId: string;
  baseUrl: string | null;
  hasApiKey: boolean;
  onChanged: () => void;
};

export function AiConnectionSection({
  accountId,
  baseUrl,
  hasApiKey,
  onChanged,
}: AiConnectionSectionProps) {
  const connection = useAiConnectionQuery(accountId, 'shared');

  return (
    <SettingsSubsection
      title="Connection"
      description="Any OpenAI-compatible endpoint. Serves chat, and embeddings unless overridden."
      action={<TestConnectionButton connection={connection} />}
    >
      <ConnectionStatusBanner connection={connection} />
      <EndpointSettingRows
        accountId={accountId}
        endpoint="shared"
        baseUrl={baseUrl}
        hasApiKey={hasApiKey}
        urlLabel="Endpoint URL"
        apiKeyDescription="Stored in the OS keychain."
        onChanged={onChanged}
      />
    </SettingsSubsection>
  );
}
