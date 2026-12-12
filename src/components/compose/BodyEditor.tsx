import Image from '@tiptap/extension-image';
import Link from '@tiptap/extension-link';
import Underline from '@tiptap/extension-underline';
import { EditorContent, useEditor } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import { forwardRef, useImperativeHandle, useState } from 'react';
import { allowNativeContextMenu } from '@/components/shared/native-context-menu';

export type BodyEditorHandle = {
  insertInlineImage: (previewUrl: string) => void;
  focus: () => void;
};
type Props = {
  value: string;
  onChange: (html: string) => void;
  onSelectionChange?: (editor: ReturnType<typeof useEditor>) => void;
};

const placeholderText = 'Write your message here…';

const BODY_EDITOR_EXTENSIONS = [
  StarterKit.configure({
    link: false,
    underline: false,
    bulletList: { HTMLAttributes: { class: 'list-disc ps-6' } },
    orderedList: { HTMLAttributes: { class: 'list-decimal ps-6' } },
    codeBlock: {
      HTMLAttributes: {
        class:
          'my-2.5 overflow-x-auto whitespace-pre rounded-md border border-code-block-line bg-code-block px-4 py-3.5 font-mono text-body-sm text-on-code-block',
      },
    },
  }),
  Underline,
  Link.configure({
    openOnClick: false,
    autolink: true,
    HTMLAttributes: { class: 'text-primary underline dark:text-dark-primary' },
  }),
  Image,
];

export const BodyEditor = forwardRef<BodyEditorHandle, Props>(
  ({ value, onChange, onSelectionChange }, ref) => {
    const [isEmpty, setIsEmpty] = useState(true);
    const editor = useEditor({
      extensions: BODY_EDITOR_EXTENSIONS,
      content: value,
      editorProps: {
        attributes: { class: 'flex-1 py-3.5 outline-none', spellcheck: 'true' },
        handleDOMEvents: { contextmenu: (_view, event) => allowNativeContextMenu(event) },
      },
      onCreate: ({ editor }) => {
        onSelectionChange?.(editor);
        setIsEmpty(editor.isEmpty);
      },
      onUpdate: ({ editor }) => {
        onChange(editor.getHTML());
        setIsEmpty(editor.isEmpty);
      },
      onSelectionUpdate: ({ editor }) => onSelectionChange?.(editor),
    });
    useImperativeHandle(
      ref,
      () => ({
        insertInlineImage: (previewUrl) => {
          editor?.chain().focus().setImage({ src: previewUrl }).run();
        },
        focus: () => {
          editor?.commands.focus();
        },
      }),
      [editor],
    );
    return (
      <div className="relative flex shrink-0 grow flex-col">
        {isEmpty && (
          <span
            aria-hidden="true"
            className="pointer-events-none absolute left-0 top-0 py-3.5 text-body-md text-outline dark:text-dark-outline"
          >
            {placeholderText}
          </span>
        )}
        <EditorContent
          editor={editor}
          className="flex grow flex-col text-body-md text-on-surface dark:text-dark-on-surface"
        />
      </div>
    );
  },
);
BodyEditor.displayName = 'BodyEditor';
