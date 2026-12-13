import { ArrowDown } from 'lucide-react';
import { ICON_SIZE } from '@/components/shared/icon-size';

export function AssistantJumpToLatest({ onClick }: { onClick: () => void }) {
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center">
      <button
        type="button"
        onClick={onClick}
        className="pointer-events-auto inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-outline-variant bg-surface-container-high px-3 py-1.5 text-label-md font-semibold tracking-normal text-on-surface shadow-sm hover:bg-surface-container-highest focus-visible:outline-2 focus-visible:outline-primary dark:border-dark-outline-variant dark:bg-dark-surface-container-high dark:text-dark-on-surface dark:hover:bg-dark-surface-container-highest"
      >
        <ArrowDown aria-hidden="true" size={ICON_SIZE.sm} />
        Jump to latest
      </button>
    </div>
  );
}
