// Sesja terminala bez DOM-u i bez `api.ts` (tylko typy): funkcje Tauri dostaje z zewnątrz.
import type { ConsoleAnswer, ConsoleMessage, ConsoleState, SshProfile, SshSettings } from './api.ts';

export type SessionApi = {
  open: (cols: number, rows: number, onMessage: (m: ConsoleMessage) => void) => Promise<string>;
  answer: (id: string, answer: ConsoleAnswer) => Promise<boolean>;
  input: (id: string, data: string) => Promise<void>;
  resize: (id: string, cols: number, rows: number) => Promise<void>;
  close: (id: string) => Promise<void>;
};

/**
 * Wiadomości mogą przyjść przed id: wszystko, co do niego potrzebne, na nie czeka.
 * Wejście idzie po jednym wywołaniu naraz (równoległe mogłyby się przestawić).
 */
export function startSession(
  api: SessionApi,
  cols: number,
  rows: number,
  on: { data: (bytes: Uint8Array) => void; state: (state: ConsoleState) => void },
) {
  let closed = false;
  let state: ConsoleState = { kind: 'connecting' };
  let queued = '';
  let sending = false;
  let size = [cols, rows];
  let sent = size;

  const set = (next: ConsoleState) => {
    if (closed) return;
    state = next;
    on.state(next);
  };
  const id = api.open(cols, rows, (m) => {
    if (closed) return;
    if (m instanceof ArrayBuffer) on.data(new Uint8Array(m));
    else set(m);
  });

  function flushSize() {
    if (size[0] === sent[0] && size[1] === sent[1]) return;
    sent = size;
    void id.then((i) => (closed ? undefined : api.resize(i, size[0], size[1]))).catch(() => {});
  }

  id.then(flushSize, (e) => set({ kind: 'closed', message: e?.message ?? String(e) }));

  async function flushInput() {
    if (sending) return;
    sending = true;
    try {
      const i = await id;
      while (queued && !closed) {
        const data = queued;
        queued = '';
        await api.input(i, data);
      }
    } catch {
      queued = '';
    }
    sending = false;
  }

  return {
    /** false: użytkownik zrezygnował z okna pliku. */
    answer: async (answer: ConsoleAnswer) => api.answer(await id, answer),
    input(data: string) {
      if (closed || state.kind !== 'open') return;
      queued += data;
      void flushInput();
    },
    resize(c: number, r: number) {
      size = [c, r];
      flushSize();
    },
    close(): Promise<void> {
      if (closed) return Promise.resolve();
      closed = true;
      return id.then(api.close).catch(() => {});
    },
  };
}

/** Dokładnie trzy pola: z dodatkowymi Rust odrzuca komendę. */
export const settingsOf = (p: Pick<SshProfile, 'host' | 'port' | 'user'>): SshSettings => ({
  host: p.host.trim(),
  port: p.port,
  user: p.user.trim(),
});
