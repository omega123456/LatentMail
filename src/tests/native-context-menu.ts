import { afterEach, beforeEach, vi } from 'vitest';

export function installWindowContextMenuBlocker() {
  const windowBlocker = vi.fn((event: Event) => event.preventDefault());
  beforeEach(() => {
    windowBlocker.mockClear();
    window.addEventListener('contextmenu', windowBlocker);
  });
  afterEach(() => {
    window.removeEventListener('contextmenu', windowBlocker);
  });
  return windowBlocker;
}

export function rightClick(target: Element): MouseEvent {
  const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}
