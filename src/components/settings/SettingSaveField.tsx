import type { HTMLAttributes } from 'react';
import { TextInput } from '@/components/shared/TextInput';
import { aiFieldSaveButton } from './styles';

export function SettingSaveField({
  label,
  draft,
  error,
  inputMode,
  placeholder,
  onChange,
  onSave,
}: {
  label: string;
  draft: string;
  error: string | null;
  inputMode?: HTMLAttributes<HTMLInputElement>['inputMode'];
  placeholder?: string;
  onChange: (value: string) => void;
  onSave: () => void;
}) {
  return (
    <div className="flex flex-col items-end gap-1">
      <div className="flex items-center gap-2.5">
        <TextInput
          aria-label={label}
          value={draft}
          inputMode={inputMode}
          placeholder={placeholder}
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
