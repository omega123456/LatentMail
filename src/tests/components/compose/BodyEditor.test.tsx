import type { Editor } from '@tiptap/react';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { createRef, useState, type RefObject } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { BodyEditor, type BodyEditorHandle } from '@/components/compose/BodyEditor';
import { EditorToolbar } from '@/components/compose/EditorToolbar';
import { installWindowContextMenuBlocker, rightClick } from '@/tests/native-context-menu';

function ComposerHarness({
  bodyRef,
  value = '<p>Hello</p>',
  editorRef,
}: {
  bodyRef: RefObject<BodyEditorHandle | null>;
  value?: string;
  editorRef?: RefObject<Editor | null>;
}) {
  const [editor, setEditor] = useState<Editor | null>(null);
  return (
    <>
      <BodyEditor
        ref={bodyRef}
        value={value}
        onChange={() => {}}
        onSelectionChange={(next) => {
          setEditor(next ?? null);
          if (editorRef) {
            editorRef.current = next ?? null;
          }
        }}
      />
      <EditorToolbar editor={editor} onLink={() => {}} />
    </>
  );
}

it('mounts and inserts an authorized inline preview, reporting changes and selection', async () => {
  const onChange = vi.fn();
  const onSelectionChange = vi.fn();
  const ref = createRef<BodyEditorHandle>();
  const { unmount } = render(
    <BodyEditor
      ref={ref}
      value="<p>Hello</p>"
      onChange={onChange}
      onSelectionChange={onSelectionChange}
    />,
  );
  await waitFor(() => expect(onSelectionChange).toHaveBeenCalled());
  onSelectionChange.mockClear();
  act(() => ref.current?.insertInlineImage('asset://inline-image'));
  expect(onChange).toHaveBeenLastCalledWith(expect.stringContaining('asset://inline-image'));
  expect(onSelectionChange).toHaveBeenCalled();
  unmount();
});

it('is inert without an onChange/onSelectionChange listener wired up', async () => {
  const ref = createRef<BodyEditorHandle>();
  const { container, unmount } = render(
    <BodyEditor ref={ref} value="<p>Hi</p>" onChange={() => {}} />,
  );

  expect(await screen.findByText('Hi')).toBeInTheDocument();
  act(() => ref.current?.insertInlineImage('asset://second-image'));
  expect(container.querySelector('img[src="asset://second-image"]')).not.toBeNull();
  unmount();
});

it('reports the editor as soon as it is created, before any selection change', async () => {
  const onSelectionChange = vi.fn();
  const ref = createRef<BodyEditorHandle>();
  render(
    <BodyEditor
      ref={ref}
      value="<p>Hi</p>"
      onChange={() => {}}
      onSelectionChange={onSelectionChange}
    />,
  );
  await waitFor(() => expect(onSelectionChange).toHaveBeenCalled());
});

it.each([
  ['Bullet List', '<ul class="list-disc ps-6">'],
  ['Numbered List', '<ol class="list-decimal ps-6">'],
  ['Code Block', '<pre class="my-2.5 overflow-x-auto whitespace-pre rounded-md'],
])(
  'renders %s markers on the list node, which preflight would otherwise strip',
  async (label, expectedTag) => {
    const user = userEvent.setup();
    const ref = createRef<BodyEditorHandle>();
    const editorRef = createRef<Editor>();
    render(<ComposerHarness bodyRef={ref} editorRef={editorRef} />);
    await waitFor(() => expect(screen.getByRole('button', { name: label })).toBeEnabled());
    await user.click(screen.getByRole('button', { name: label }));
    expect(editorRef.current?.getHTML()).toContain(expectedTag);
  },
);

it('wraps a multi-paragraph selection in one code block, not one per paragraph', async () => {
  const user = userEvent.setup();
  const ref = createRef<BodyEditorHandle>();
  const editorRef = createRef<Editor>();
  render(<ComposerHarness bodyRef={ref} editorRef={editorRef} value="<p>first</p><p>second</p>" />);
  await waitFor(() => expect(editorRef.current).not.toBeNull());
  act(() => {
    editorRef.current?.commands.selectAll();
  });
  await user.click(screen.getByRole('button', { name: 'Code Block' }));

  const html = editorRef.current?.getHTML() ?? '';
  expect(html.match(/<pre/g)).toHaveLength(1);
  expect(html).toContain('first\nsecond');
});

it('exposes an imperative focus method for focus-on-open behaviour', () => {
  const ref = createRef<BodyEditorHandle>();
  render(<BodyEditor ref={ref} value="<p>Hi</p>" onChange={() => {}} />);
  expect(() => ref.current?.focus()).not.toThrow();
});

describe('right-click inside the composer', () => {
  const windowBlocker = installWindowContextMenuBlocker();

  it('reaches the native spell-checking menu, past the window-level blocker', async () => {
    render(<BodyEditor value="<p>Hi</p>" onChange={() => {}} />);
    const paragraph = await screen.findByText('Hi');

    const event = rightClick(paragraph);

    expect(windowBlocker).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
    expect(paragraph.closest('[contenteditable]')).toHaveAttribute('spellcheck', 'true');
  });

  it('stays blocked outside the editor', async () => {
    render(
      <>
        <BodyEditor value="<p>Hi</p>" onChange={() => {}} />
        <button type="button">Outside</button>
      </>,
    );
    await screen.findByText('Hi');

    const event = rightClick(screen.getByRole('button', { name: 'Outside' }));

    expect(windowBlocker).toHaveBeenCalledOnce();
    expect(event.defaultPrevented).toBe(true);
  });
});
