import { useId, type KeyboardEvent, type PointerEvent } from 'react';
import { DropdownMenu } from 'radix-ui';
import { Brain, Check, ChevronDown, RotateCcw } from 'lucide-react';
import { POPOVER_SIDE_OFFSET_PX } from '@/components/shared/floating-offsets';
import { ICON_SIZE } from '@/components/shared/icon-size';
import { menuItemClass, popoverPanelClass } from '@/components/shared/styles';
import {
  chatThinkingOverride,
  THINKING_LEVEL_OPTIONS,
  thinkingLevelLabel,
  type ThinkingLevelOption,
} from '@/lib/ai/thinking-level';
import type { ThinkingLevel } from '@/lib/types/ipc';
import { useAssistantStore } from '@/stores/assistant';

const triggerClass =
  'flex cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-full py-1 pl-1.5 pr-2 text-label-md font-medium text-on-surface-variant hover:bg-surface-container focus-visible:outline-2 focus-visible:outline-primary data-[state=open]:bg-surface-container aria-disabled:cursor-not-allowed aria-disabled:opacity-60 aria-disabled:hover:bg-transparent dark:text-dark-on-surface-variant dark:hover:bg-dark-surface-container dark:focus-visible:outline-dark-primary dark:data-[state=open]:bg-dark-surface-container dark:aria-disabled:hover:bg-transparent';
const contentClass = `${popoverPanelClass} flex w-72 flex-col gap-0.5 p-1.5`;
const levelItemClass = `flex items-start gap-2.5 ${menuItemClass}`;
const resetItemClass = `flex items-center gap-2.5 ${menuItemClass}`;
const mutedTextClass = 'text-on-surface-variant dark:text-dark-on-surface-variant';
const MENU_FOOTNOTE = 'For this chat only. Some models ignore this.';
const TAB_KEY = 'Tab';

function LevelItem({
  option,
  isAccountDefault,
  onChoose,
}: {
  option: ThinkingLevelOption;
  isAccountDefault: boolean;
  onChoose: (level: ThinkingLevel) => void;
}) {
  return (
    <DropdownMenu.RadioItem
      value={option.value}
      onSelect={() => onChoose(option.value)}
      className={levelItemClass}
    >
      <span className="flex h-5 w-4 shrink-0 items-center justify-center">
        <DropdownMenu.ItemIndicator>
          <Check aria-hidden="true" size={ICON_SIZE.base} />
        </DropdownMenu.ItemIndicator>
      </span>
      <span className="flex min-w-0 flex-col">
        <span className="flex items-center gap-2">
          {option.label}
          {isAccountDefault && (
            <span
              className={`rounded-full bg-surface-container-high px-1.5 text-label-sm font-medium ${mutedTextClass} dark:bg-dark-surface-container-high`}
            >
              Default
            </span>
          )}
        </span>
        <span className={`text-label-md font-normal ${mutedTextClass}`}>{option.description}</span>
      </span>
    </DropdownMenu.RadioItem>
  );
}

function ResetToDefaultItem({
  accountDefault,
  onReset,
}: {
  accountDefault: ThinkingLevel;
  onReset: () => void;
}) {
  return (
    <>
      <DropdownMenu.Separator className="mx-1 my-1 h-px bg-outline-variant/40 dark:bg-dark-outline-variant" />
      <DropdownMenu.Item onSelect={onReset} className={resetItemClass}>
        <RotateCcw aria-hidden="true" size={ICON_SIZE.base} className={mutedTextClass} />
        Use account default ({thinkingLevelLabel(accountDefault)})
      </DropdownMenu.Item>
    </>
  );
}

type ThinkingChoice = {
  level: ThinkingLevel;
  accountDefault: ThinkingLevel;
  overridden: boolean;
  chooseLevel: (choice: ThinkingLevel) => void;
  resetToDefault: () => void;
};

function useThinkingChoice(accountDefault: ThinkingLevel): ThinkingChoice {
  const override = useAssistantStore((assistant) => assistant.thinkingOverride);
  const setThinkingOverride = useAssistantStore((assistant) => assistant.setThinkingOverride);
  const level = override ?? accountDefault;
  const differingOverride = chatThinkingOverride({ choice: level, accountDefault: accountDefault });
  return {
    level: level,
    accountDefault: accountDefault,
    overridden: differingOverride !== undefined,
    chooseLevel: (choice) =>
      setThinkingOverride(chatThinkingOverride({ choice: choice, accountDefault: accountDefault })),
    resetToDefault: () => setThinkingOverride(undefined),
  };
}

function OverrideDescription({ id, choice }: { id: string; choice: ThinkingChoice }) {
  if (!choice.overridden) return null;
  return (
    <span id={id} className="sr-only">
      Differs from account default: {thinkingLevelLabel(choice.accountDefault)}
    </span>
  );
}

function ThinkingMenuContent({ choice }: { choice: ThinkingChoice }) {
  return (
    <DropdownMenu.Portal>
      <DropdownMenu.Content
        side="top"
        align="start"
        sideOffset={POPOVER_SIDE_OFFSET_PX}
        className={contentClass}
      >
        <DropdownMenu.RadioGroup value={choice.level}>
          {THINKING_LEVEL_OPTIONS.map((option) => (
            <LevelItem
              key={option.value}
              option={option}
              isAccountDefault={option.value === choice.accountDefault}
              onChoose={choice.chooseLevel}
            />
          ))}
        </DropdownMenu.RadioGroup>
        {choice.overridden && (
          <ResetToDefaultItem
            accountDefault={choice.accountDefault}
            onReset={choice.resetToDefault}
          />
        )}
        <p className={`text-balance px-2 pb-1 pt-1.5 text-label-md font-normal ${mutedTextClass}`}>
          {MENU_FOOTNOTE}
        </p>
      </DropdownMenu.Content>
    </DropdownMenu.Portal>
  );
}

export function AssistantThinkingMenu({
  accountDefault,
  answering,
}: {
  accountDefault: ThinkingLevel;
  answering: boolean;
}) {
  const choice = useThinkingChoice(accountDefault);
  const descriptionId = useId();
  const label = thinkingLevelLabel(choice.level);
  const describedBy = choice.overridden ? descriptionId : undefined;

  const blockPointerWhileAnswering = (event: PointerEvent) => {
    if (answering) event.preventDefault();
  };
  const blockKeysWhileAnswering = (event: KeyboardEvent) => {
    if (!answering) return;
    if (event.key === TAB_KEY) return;
    event.preventDefault();
  };

  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild>
        <button
          type="button"
          aria-label={`Thinking, ${label}`}
          aria-describedby={describedBy}
          aria-disabled={answering}
          onPointerDown={blockPointerWhileAnswering}
          onKeyDown={blockKeysWhileAnswering}
          className={triggerClass}
        >
          <Brain aria-hidden="true" size={ICON_SIZE.sm} />
          Thinking
          <span className="font-semibold text-on-surface dark:text-dark-on-surface">{label}</span>
          {choice.overridden && (
            <span
              aria-hidden="true"
              data-testid="thinking-override-dot"
              className="size-chip-dot rounded-full bg-primary dark:bg-dark-primary"
            />
          )}
          <ChevronDown aria-hidden="true" size={ICON_SIZE.xxs} />
        </button>
      </DropdownMenu.Trigger>
      <OverrideDescription id={descriptionId} choice={choice} />
      <ThinkingMenuContent choice={choice} />
    </DropdownMenu.Root>
  );
}
