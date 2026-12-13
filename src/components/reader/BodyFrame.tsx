import { useCallback, useState } from 'react';
import DOMPurify from 'dompurify';
import { invoke } from '@/lib/ipc/commands';
import { selawikFontFaceCss, uiFontStack } from '@/lib/ui-font';

const maxFrameHeight = 32000;
const unmeasuredFrameHeight = 1;
const srcdocDocumentUrl = 'about:srcdoc';
const allowedUriSchemes =
  /^(?:(?:(?:f|ht)tps?|mailto|tel|callto|sms|cid|xmpp|matrix|inlineimg|remoteimg):|[^a-z]|[a-z+.-]+(?:[^a-z+.:-]|$))/i;

type HeightReporter = (height: number) => void;

function linkHrefAt(target: EventTarget | null): string | null {
  const link = (target as Element | null)?.closest('a[href]');
  if (!link) return null;
  return link.getAttribute('href') ?? '';
}

function readySrcdocDocument(frame: HTMLIFrameElement): Document | null {
  if (!frame.isConnected) return null;
  const frameDocument = frame.contentDocument;
  if (!frameDocument?.body) return null;
  if (frameDocument.URL !== srcdocDocumentUrl) return null;
  return frameDocument;
}

class AttachedFrameDocument {
  private readonly resizeObserver = new ResizeObserver(() => this.measure());
  private attached = true;
  private reportedHeight = 0;

  constructor(
    private readonly frame: HTMLIFrameElement,
    readonly document: Document,
    private readonly reportHeight: HeightReporter,
  ) {
    document.addEventListener('contextmenu', this.forwardContextMenu);
    document.addEventListener('click', this.openClickedLink);
    this.resizeObserver.observe(document.body);
    this.measure();
  }

  measure() {
    if (!this.isCurrent()) return;
    const contentHeight = this.document.documentElement.scrollHeight;
    if (contentHeight <= 0) return;
    const frameHeight = Math.min(contentHeight, maxFrameHeight);
    if (frameHeight === this.reportedHeight) return;
    this.reportedHeight = frameHeight;
    this.reportHeight(frameHeight);
  }

  detach() {
    this.attached = false;
    this.resizeObserver.disconnect();
    this.document.removeEventListener('contextmenu', this.forwardContextMenu);
    this.document.removeEventListener('click', this.openClickedLink);
  }

  private isCurrent() {
    return this.attached && this.frame.contentDocument === this.document;
  }

  private readonly forwardContextMenu = (menu: MouseEvent) => {
    menu.preventDefault();
    this.frame.dataset.contextHref = linkHrefAt(menu.target) ?? '';
    const bounds = this.frame.getBoundingClientRect();
    this.frame.dispatchEvent(
      new MouseEvent('contextmenu', {
        bubbles: true,
        cancelable: true,
        clientX: bounds.left + menu.clientX,
        clientY: bounds.top + menu.clientY,
      }),
    );
  };

  private readonly openClickedLink = (click: MouseEvent) => {
    const href = linkHrefAt(click.target);
    if (href === null) return;
    click.preventDefault();
    void invoke('open_external_url', { url: href });
  };
}

class FrameDocumentWatcher {
  private attachment: AttachedFrameDocument | null = null;
  private scheduledCheck = 0;
  private watching = true;

  constructor(
    private readonly frame: HTMLIFrameElement,
    private readonly reportHeight: HeightReporter,
  ) {
    frame.addEventListener('load', this.handleLoad);
    this.scheduleCheck();
  }

  stop() {
    this.watching = false;
    cancelAnimationFrame(this.scheduledCheck);
    this.frame.removeEventListener('load', this.handleLoad);
    this.attachment?.detach();
    this.attachment = null;
  }

  private scheduleCheck() {
    this.scheduledCheck = requestAnimationFrame(this.handleAnimationFrame);
  }

  private readonly handleAnimationFrame = () => {
    this.attachToReadyDocument();
    if (!this.watching) return;
    if (this.attachment) return;
    this.scheduleCheck();
  };

  private readonly handleLoad = () => {
    this.attachToReadyDocument();
    this.attachment?.measure();
  };

  private attachToReadyDocument() {
    if (!this.watching) return;
    const srcdocDocument = readySrcdocDocument(this.frame);
    if (!srcdocDocument) return;
    if (this.attachment?.document === srcdocDocument) return;
    this.attachment?.detach();
    this.attachment = new AttachedFrameDocument(this.frame, srcdocDocument, this.reportHeight);
  }
}

function buildFrameSrcDoc(html: string, allowRemoteImages: boolean, dark: boolean): string {
  const remoteImageSources = ' remoteimg: http://remoteimg.localhost https: http:';
  const frameCsp = `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data: inlineimg: http://inlineimg.localhost${allowRemoteImages ? remoteImageSources : ''}; style-src 'unsafe-inline'; font-src 'self'; form-action 'none'">`;
  const textColor = dark ? '#c3c6d7' : '#414755';
  const markerColor = dark ? '#b4c5ff' : '#0058bc';
  const sanitized = DOMPurify.sanitize(html, {
    ADD_TAGS: ['style'],
    FORCE_BODY: true,
    ALLOWED_URI_REGEXP: allowedUriSchemes,
  });
  return `${frameCsp}<style>${selawikFontFaceCss}body{margin:0;color:${textColor};font-family:${uiFontStack};font-size:16px;line-height:1.625;overflow-wrap:break-word}ul,ol{padding-left:24px}li{margin-bottom:8px}li::marker{color:${markerColor}}</style>${sanitized}`;
}

function HtmlFrame({ srcDoc, heightConstrained }: { srcDoc: string; heightConstrained: boolean }) {
  const [height, setHeight] = useState(unmeasuredFrameHeight);
  const watchFrame = useCallback((frame: HTMLIFrameElement) => {
    const watcher = new FrameDocumentWatcher(frame, setHeight);
    return () => watcher.stop();
  }, []);
  return (
    <iframe
      ref={watchFrame}
      aria-label="Message body"
      title="Message body"
      className={heightConstrained ? 'h-full w-full overflow-auto border-0' : 'w-full border-0'}
      height={heightConstrained ? undefined : height}
      srcDoc={srcDoc}
    />
  );
}

export function BodyFrame({
  html,
  text,
  allowRemoteImages = false,
  heightConstrained = false,
}: {
  html: string | null;
  text: string | null;
  allowRemoteImages?: boolean;
  heightConstrained?: boolean;
}) {
  if (!html && !text)
    return (
      <p className="text-body-sm text-on-surface-variant dark:text-dark-on-surface-variant">
        This message has no content.
      </p>
    );
  if (!html)
    return (
      <pre className="select-text whitespace-pre-wrap font-ui text-body-sm text-on-surface dark:text-dark-on-surface">
        {text}
      </pre>
    );
  const dark = document.documentElement.classList.contains('dark');
  const srcDoc = buildFrameSrcDoc(html, allowRemoteImages, dark);
  return <HtmlFrame key={srcDoc} srcDoc={srcDoc} heightConstrained={heightConstrained} />;
}
