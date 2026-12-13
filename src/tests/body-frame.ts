import { screen, waitFor } from '@testing-library/react';
import { expect } from 'vitest';

export const SRCDOC_DOCUMENT_URL = 'about:srcdoc';
export const BLANK_DOCUMENT_URL = 'about:blank';
export const SETTLED_BODY_HEIGHT = 480;

export function setLayoutHeight(frameDocument: Document, layoutHeight: number) {
  Object.defineProperty(frameDocument.documentElement, 'scrollHeight', {
    configurable: true,
    value: layoutHeight,
  });
}

export function exposeFrameDocument(
  frame: HTMLIFrameElement,
  { url, html, layoutHeight }: { url: string; html: string; layoutHeight: number },
): Document {
  const frameDocument = new DOMParser().parseFromString(html, 'text/html');
  Object.defineProperty(frameDocument, 'URL', { configurable: true, value: url });
  setLayoutHeight(frameDocument, layoutHeight);
  Object.defineProperty(frame, 'contentDocument', {
    configurable: true,
    get: () => frameDocument,
  });
  return frameDocument;
}

export function exposeSrcdocDocument(frame: HTMLIFrameElement, layoutHeight: number): Document {
  return exposeFrameDocument(frame, {
    url: SRCDOC_DOCUMENT_URL,
    html: frame.srcdoc,
    layoutHeight: layoutHeight,
  });
}

function bodyFrames() {
  return screen.queryAllByTitle<HTMLIFrameElement>('Message body');
}

function showsSrcdocDocument(frame: HTMLIFrameElement) {
  return frame.contentDocument?.URL === SRCDOC_DOCUMENT_URL;
}

function layOutBodyFrame(frame: HTMLIFrameElement) {
  if (showsSrcdocDocument(frame)) return;
  exposeSrcdocDocument(frame, SETTLED_BODY_HEIGHT);
}

function measuredHeight(frame: HTMLIFrameElement) {
  return frame.getAttribute('height');
}

export async function waitForBodyFramesToSettle() {
  await waitFor(() => {
    const frames = bodyFrames();
    frames.forEach(layOutBodyFrame);
    const settledHeights = frames.map(() => String(SETTLED_BODY_HEIGHT));
    expect(frames.map(measuredHeight)).toEqual(settledHeights);
  });
}
