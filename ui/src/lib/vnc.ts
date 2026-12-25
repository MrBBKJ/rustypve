// Sesja VNC bez DOM-u i bez `api.ts` (tylko typy): funkcje Tauri dostaje z zewnątrz.
import { t } from './i18n.ts';
import type { ConsoleMessage, ConsoleState, VncInput } from './api.ts';

export type VncApi = {
  open: (onMessage: (m: ConsoleMessage) => void) => Promise<string>;
  input: (id: string, events: VncInput[]) => Promise<void>;
  ack: (id: string, bytes: number) => Promise<void>;
  close: (id: string) => Promise<void>;
};

/** `pixels`: null, gdy rodzaj ich nie ma albo ramka jest niepełna. */
export type Frame = {
  kind: number;
  x: number;
  y: number;
  w: number;
  h: number;
  pixels: Uint8ClampedArray<ArrayBuffer> | null;
};

export function parseFrame(buffer: ArrayBuffer): Frame | null {
  if (buffer.byteLength < 12) return null;
  const v = new DataView(buffer);
  const [x, y, w, h] = [4, 6, 8, 10].map((o) => v.getUint16(o, true));
  const full = w > 0 && h > 0 && buffer.byteLength >= 12 + w * h * 4;
  const pixels = full ? new Uint8ClampedArray(buffer, 12, w * h * 4) : null;
  return { kind: v.getUint8(0), x, y, w, h, pixels };
}

/** Potwierdzenia zbiorczo: co 64 KiB albo 50 ms po ostatniej ramce (limit w Rust to 8 MiB). */
const ACK_BATCH = 64 * 1024;

export function startVnc(
  api: VncApi,
  on: { frame: (frame: Frame) => void; state: (state: ConsoleState) => void },
) {
  let closed = false;
  let open = false;
  let session: string | null = null;
  let unacked = 0;
  let ackTimer: ReturnType<typeof setTimeout> | undefined;
  let queue: VncInput[] = [];
  let inputTimer: ReturnType<typeof setTimeout> | undefined;
  /** Wejście po jednym wywołaniu naraz: równoległe mogłyby się przestawić. */
  let chain: Promise<unknown> = Promise.resolve();

  function ack() {
    clearTimeout(ackTimer);
    ackTimer = undefined;
    if (session === null || !unacked) return;
    void api.ack(session, unacked).catch(() => {});
    unacked = 0;
  }

  function state(next: ConsoleState) {
    if (closed) return;
    open = next.kind === 'open';
    on.state(next);
  }

  const id = api.open((m) => {
    if (closed) return;
    if (!(m instanceof ArrayBuffer)) return state(m);
    const frame = parseFrame(m);
    try {
      if (frame) on.frame(frame);
    } finally {
      // Także pominięta: bez tego obraz staje.
      unacked += m.byteLength;
      if (unacked >= ACK_BATCH) ack();
      else ackTimer ??= setTimeout(ack, 50);
    }
  });
  id.then(
    (i) => {
      session = i;
      ack();
    },
    (e) => state({ kind: 'closed', message: e?.message ?? String(e) }),
  );

  function flush(): Promise<unknown> {
    clearTimeout(inputTimer);
    inputTimer = undefined;
    const batch = queue;
    queue = [];
    if (batch.length) {
      chain = chain.then(async () => api.input(await id, batch)).catch(() => {});
    }
    return chain;
  }

  return {
    /** Ruchy myszy łączone co ~16 ms, klawisze od razu. */
    input(event: VncInput) {
      if (closed || !open) return;
      if (event.kind === 'mouseMove' && queue.at(-1)?.kind === 'mouseMove') queue.pop();
      queue.push(event);
      if (['key', 'releaseAll', 'ctrlAltDel'].includes(event.kind)) void flush();
      else inputTimer ??= setTimeout(flush, 16);
    },
    /** Błąd (np. za długi tekst) wraca do wywołującego. */
    async paste(text: string) {
      // Tekst zostaje w oknie.
      if (closed || !open) throw new Error(t('Rozłączono'));
      await flush();
      const sent = chain.then(async () =>
        api.input(await id, [{ kind: 'text', text: text.replace(/\r\n?/g, '\n') }]),
      );
      chain = sent.catch(() => {});
      await sent;
    },
    close(): Promise<void> {
      if (closed) return Promise.resolve();
      // Wciśnięte klawisze nie mogą zostać w maszynie.
      if (open) queue.push({ kind: 'releaseAll' });
      const flushed = flush();
      closed = true;
      clearTimeout(ackTimer);
      return flushed.then(async () => api.close(await id)).catch(() => {});
    },
  };
}

/** Obraz wpasowany w ramkę jak `object-fit: contain`. */
export function fit(box: { width: number; height: number }, w: number, h: number) {
  const scale = Math.min(box.width / w, box.height / h) || 1;
  return { scale, left: (box.width - w * scale) / 2, top: (box.height - h * scale) / 2 };
}

/** Punkt względem ramki → piksel pulpitu. */
export function desktopPoint(
  x: number,
  y: number,
  box: { width: number; height: number },
  w: number,
  h: number,
) {
  const f = fit(box, w, h);
  const at = (p: number, max: number) => Math.max(0, Math.min(max - 1, Math.floor(p / f.scale)));
  return { x: at(x - f.left, w), y: at(y - f.top, h) };
}
