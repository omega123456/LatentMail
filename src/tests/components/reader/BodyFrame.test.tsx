import { StrictMode } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import {
  BLANK_DOCUMENT_URL,
  exposeFrameDocument,
  exposeSrcdocDocument,
  setLayoutHeight,
  waitForBodyFramesToSettle,
} from '@/tests/body-frame';
import { BodyFrame } from '@/components/reader/BodyFrame';
import { ipc } from '@/tests/ipc-mock';
import { triggerResizeObservers } from '@/tests/dom';

const UNMEASURED_HEIGHT = '1';
const BLANK_LAYOUT_HEIGHT = 8;
const SRCDOC_LAYOUT_HEIGHT = 1745;
const GROWN_LAYOUT_HEIGHT = 2010;
const LOADED_LAYOUT_HEIGHT = 2240;
const OVERSIZED_LAYOUT_HEIGHT = 50000;
const MAX_FRAME_HEIGHT = '32000';
const REPLACEMENT_LAYOUT_HEIGHT = 640;
const STALE_LAYOUT_HEIGHT = 999;
const LINKED_BODY = '<p>Body</p><a href="https://example.com">Safe link</a>';

class ControlledAnimationFrames {
  private readonly pending = new Map<number, FrameRequestCallback>();
  private nextHandle = 1;
  private readonly requestSpy = vi
    .spyOn(window, 'requestAnimationFrame')
    .mockImplementation((callback) => this.request(callback));
  private readonly cancelSpy = vi
    .spyOn(window, 'cancelAnimationFrame')
    .mockImplementation((handle) => this.pending.delete(handle));

  get pendingCount() {
    return this.pending.size;
  }

  get requestCount() {
    return this.requestSpy.mock.calls.length;
  }

  run() {
    const callbacks = this.takePending();
    act(() => callbacks.forEach((callback) => callback(0)));
  }

  takePending() {
    const callbacks = [...this.pending.values()];
    this.pending.clear();
    return callbacks;
  }

  restore() {
    this.requestSpy.mockRestore();
    this.cancelSpy.mockRestore();
  }

  private request(callback: FrameRequestCallback) {
    const handle = this.nextHandle;
    this.nextHandle += 1;
    this.pending.set(handle, callback);
    return handle;
  }
}

let animationFrames: ControlledAnimationFrames;

beforeEach(() => {
  animationFrames = new ControlledAnimationFrames();
});

afterEach(() => {
  animationFrames.restore();
});

function bodyFrame() {
  return screen.getByTitle<HTMLIFrameElement>('Message body');
}

function resizeObservers() {
  return window.__resizeObserverInstances__ ?? [];
}

function showSrcdocDocument(frame: HTMLIFrameElement, layoutHeight: number) {
  const frameDocument = exposeSrcdocDocument(frame, layoutHeight);
  animationFrames.run();
  return frameDocument;
}

function clickLink(frameDocument: Document) {
  frameDocument
    .querySelector('a')
    ?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
}

it('renders empty and plain alternatives without an iframe or frame work', () => {
  const { rerender } = render(<BodyFrame html={null} text={null} />);
  expect(screen.getByText('This message has no content.')).toBeInTheDocument();
  rerender(<BodyFrame html={null} text={'Plain body'} />);
  expect(screen.getByText('Plain body')).toBeInTheDocument();
  expect(screen.queryByTitle('Message body')).not.toBeInTheDocument();
  expect(animationFrames.requestCount).toBe(0);
});

it('sanitizes HTML and opens clicked links through centralized IPC', () => {
  const openExternal = vi.fn();
  ipc.override('open_external_url', openExternal);
  render(
    <BodyFrame
      html={'<a href="https://example.com">Safe link</a><script>bad()</script>'}
      text={null}
    />,
  );
  const frame = bodyFrame();
  expect(frame).not.toHaveAttribute('sandbox');
  expect(frame.getAttribute('srcdoc')).toContain("default-src 'none'");
  expect(frame.getAttribute('srcdoc')).toContain("form-action 'none'");
  expect(frame.getAttribute('srcdoc')).not.toContain('<script>');
  expect(frame.getAttribute('srcdoc')).toContain('overflow-wrap:break-word');
  expect(frame.getAttribute('srcdoc')).not.toContain('word-break');
  const frameDocument = showSrcdocDocument(frame, SRCDOC_LAYOUT_HEIGHT);
  frameDocument.querySelector('p')?.click();
  clickLink(frameDocument);
  expect(openExternal).toHaveBeenCalledOnce();
  expect(openExternal).toHaveBeenCalledWith({ url: 'https://example.com' });
});

it('keeps proxied image sources and still drops executable ones', async () => {
  animationFrames.restore();
  const proxied = 'remoteimg://localhost/?url=https%3A%2F%2Fclaude.ai%2Fa.gif';
  render(
    <BodyFrame
      html={`<img src="${proxied}"><img src="javascript:bad()"><div style="background:url(${proxied})"></div>`}
      text={null}
      allowRemoteImages
    />,
  );
  const srcdoc = bodyFrame().getAttribute('srcdoc') ?? '';
  expect(srcdoc).toContain(`<img src="${proxied}">`);
  expect(srcdoc).toContain(`background:url(${proxied})`);
  expect(srcdoc).not.toContain('javascript:');
  await waitForBodyFramesToSettle();
});

it('keeps inline image sources even when remote images stay blocked', async () => {
  animationFrames.restore();
  const inline = 'inlineimg://localhost/?account=a&message=m&cid=logo';
  render(<BodyFrame html={`<img src="${inline}">`} text={null} />);
  const srcdoc = bodyFrame().getAttribute('srcdoc') ?? '';
  expect(srcdoc).toContain(`<img src="${inline.replaceAll('&', '&amp;')}">`);
  await waitForBodyFramesToSettle();
});

it('cancels the native right-click menu and forwards it to the reader menu', () => {
  render(<BodyFrame html={LINKED_BODY} text={null} />);
  const frame = bodyFrame();
  const frameDocument = showSrcdocDocument(frame, SRCDOC_LAYOUT_HEIGHT);
  const forwarded = vi.fn();
  frame.addEventListener('contextmenu', forwarded);
  const menu = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
  frameDocument.querySelector('p')?.dispatchEvent(menu);

  expect(menu.defaultPrevented).toBe(true);
  expect(forwarded).toHaveBeenCalledOnce();
  expect(frame.dataset.contextHref).toBe('');

  frameDocument
    .querySelector('a')
    ?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));

  expect(frame.dataset.contextHref).toBe('https://example.com');
});

it('shows the srcdoc body as soon as it has layout, ignoring the initial blank document', () => {
  render(<BodyFrame html={LINKED_BODY} text={null} />);
  const frame = bodyFrame();
  exposeFrameDocument(frame, {
    url: BLANK_DOCUMENT_URL,
    html: '<p></p>',
    layoutHeight: BLANK_LAYOUT_HEIGHT,
  });
  animationFrames.run();
  fireEvent.load(frame);
  animationFrames.run();
  expect(frame).toHaveAttribute('height', UNMEASURED_HEIGHT);
  expect(animationFrames.pendingCount).toBe(1);

  const srcdocDocument = exposeSrcdocDocument(frame, SRCDOC_LAYOUT_HEIGHT);
  srcdocDocument.body.remove();
  animationFrames.run();
  expect(frame).toHaveAttribute('height', UNMEASURED_HEIGHT);
  expect(animationFrames.pendingCount).toBe(1);

  srcdocDocument.documentElement.append(srcdocDocument.createElement('body'));
  animationFrames.run();
  expect(frame).toHaveAttribute('height', String(SRCDOC_LAYOUT_HEIGHT));
  expect(animationFrames.pendingCount).toBe(0);
});

it('follows later layout, ignores zero readings, remeasures on load and caps the height', () => {
  render(<BodyFrame html={LINKED_BODY} text={null} />);
  const frame = bodyFrame();
  const frameDocument = showSrcdocDocument(frame, SRCDOC_LAYOUT_HEIGHT);

  setLayoutHeight(frameDocument, GROWN_LAYOUT_HEIGHT);
  triggerResizeObservers(0);
  expect(frame).toHaveAttribute('height', String(GROWN_LAYOUT_HEIGHT));

  setLayoutHeight(frameDocument, 0);
  triggerResizeObservers(0);
  expect(frame).toHaveAttribute('height', String(GROWN_LAYOUT_HEIGHT));

  setLayoutHeight(frameDocument, LOADED_LAYOUT_HEIGHT);
  fireEvent.load(frame);
  expect(frame).toHaveAttribute('height', String(LOADED_LAYOUT_HEIGHT));

  setLayoutHeight(frameDocument, OVERSIZED_LAYOUT_HEIGHT);
  triggerResizeObservers(0);
  expect(frame).toHaveAttribute('height', MAX_FRAME_HEIGHT);
});

it('wires each document once however often it loads', () => {
  const openExternal = vi.fn();
  ipc.override('open_external_url', openExternal);
  render(<BodyFrame html={LINKED_BODY} text={null} />);
  const frame = bodyFrame();
  const frameDocument = exposeSrcdocDocument(frame, SRCDOC_LAYOUT_HEIGHT);
  fireEvent.load(frame);
  animationFrames.run();
  fireEvent.load(frame);
  const forwarded = vi.fn();
  frame.addEventListener('contextmenu', forwarded);

  clickLink(frameDocument);
  frameDocument
    .querySelector('p')
    ?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));

  expect(resizeObservers()).toHaveLength(1);
  expect(openExternal).toHaveBeenCalledOnce();
  expect(forwarded).toHaveBeenCalledOnce();
});

it('keeps one frame across unchanged rerenders', () => {
  const { rerender } = render(<BodyFrame html="<p>Hello</p>" text={null} />);
  const frame = bodyFrame();
  const requestsAfterMount = animationFrames.requestCount;
  rerender(<BodyFrame html="<p>Hello</p>" text={null} />);
  rerender(<BodyFrame html="<p>Hello</p>" text={null} />);
  expect(bodyFrame()).toBe(frame);
  expect(animationFrames.requestCount).toBe(requestsAfterMount);
});

it('gives a replaced source a fresh frame that old callbacks cannot touch', () => {
  const openExternal = vi.fn();
  ipc.override('open_external_url', openExternal);
  const { rerender } = render(<BodyFrame html={LINKED_BODY} text={null} />);
  const oldFrame = bodyFrame();
  const oldDocument = showSrcdocDocument(oldFrame, SRCDOC_LAYOUT_HEIGHT);

  rerender(<BodyFrame html={`${LINKED_BODY}<p>Changed</p>`} text={null} />);
  const newFrame = bodyFrame();
  expect(newFrame).not.toBe(oldFrame);
  expect(newFrame).toHaveAttribute('height', UNMEASURED_HEIGHT);

  setLayoutHeight(oldDocument, STALE_LAYOUT_HEIGHT);
  triggerResizeObservers(0);
  clickLink(oldDocument);
  expect(newFrame).toHaveAttribute('height', UNMEASURED_HEIGHT);
  expect(openExternal).not.toHaveBeenCalled();

  const newDocument = showSrcdocDocument(newFrame, REPLACEMENT_LAYOUT_HEIGHT);
  expect(newFrame).toHaveAttribute('height', String(REPLACEMENT_LAYOUT_HEIGHT));
  clickLink(newDocument);
  expect(openExternal).toHaveBeenCalledOnce();
});

it('cancels the pending readiness check on unmount', () => {
  const { unmount } = render(<BodyFrame html={LINKED_BODY} text={null} />);
  exposeSrcdocDocument(bodyFrame(), SRCDOC_LAYOUT_HEIGHT);
  expect(animationFrames.pendingCount).toBe(1);
  unmount();
  expect(animationFrames.pendingCount).toBe(0);
});

it('ignores a readiness check that fires after its frame is gone', () => {
  const { unmount } = render(<BodyFrame html={LINKED_BODY} text={null} />);
  exposeSrcdocDocument(bodyFrame(), SRCDOC_LAYOUT_HEIGHT);
  const staleChecks = animationFrames.takePending();
  unmount();
  staleChecks.forEach((check) => check(0));
  expect(animationFrames.pendingCount).toBe(0);
  expect(resizeObservers()).toHaveLength(0);
});

it('detaches an attached document when the body stops being HTML', () => {
  const openExternal = vi.fn();
  ipc.override('open_external_url', openExternal);
  const { rerender } = render(<BodyFrame html={LINKED_BODY} text={null} />);
  const frameDocument = showSrcdocDocument(bodyFrame(), SRCDOC_LAYOUT_HEIGHT);
  rerender(<BodyFrame html={null} text={'Plain body'} />);
  clickLink(frameDocument);
  triggerResizeObservers(0);
  expect(openExternal).not.toHaveBeenCalled();
  expect(screen.getByText('Plain body')).toBeInTheDocument();
});

it('wires a single document under Strict Mode', () => {
  const openExternal = vi.fn();
  ipc.override('open_external_url', openExternal);
  render(
    <StrictMode>
      <BodyFrame html={LINKED_BODY} text={null} />
    </StrictMode>,
  );
  const frame = bodyFrame();
  expect(animationFrames.pendingCount).toBe(1);
  const frameDocument = showSrcdocDocument(frame, SRCDOC_LAYOUT_HEIGHT);
  expect(frame).toHaveAttribute('height', String(SRCDOC_LAYOUT_HEIGHT));
  clickLink(frameDocument);
  expect(resizeObservers()).toHaveLength(1);
  expect(openExternal).toHaveBeenCalledOnce();
});
