// Wklejanie do terminala i linki z serwera. xterm.js nie usuwa ESC ze schowka, więc
// `ESC[201~` kończyłby bracketed paste i reszta poszłaby jako polecenie.

/** Wszystkie znaki C0, DEL i C1 poza Tab, LF i CR. */
const CONTROL = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g;

export const cleanPaste = (text: string) => text.replace(CONTROL, '');

type Paste = Pick<ClipboardEvent, 'clipboardData' | 'preventDefault' | 'stopPropagation'>;
type Target = { modes: { bracketedPasteMode: boolean }; paste: (text: string) => void };

/** Dla nasłuchu w fazie capture: xterm nie dostaje zdarzenia, tylko oczyszczony tekst. */
export function takePaste(e: Paste, term: Target, ask: (text: string) => void) {
  e.preventDefault();
  e.stopPropagation();
  const text = cleanPaste(e.clipboardData?.getData('text/plain') ?? '');
  if (!text) return;
  // Bez bracketed paste serwer wykonuje każdą linię od razu.
  if (!term.modes.bracketedPasteMode && /[\r\n]/.test(text)) ask(text);
  else term.paste(text);
}

export const lineCount = (text: string) => text.replace(/(\r\n|\r|\n)$/, '').split(/\r\n|\r|\n/).length;

/** Linki OSC 8 się nie otwierają: domyślna obsługa pyta przez `confirm`, a w Tauri to Promise. */
export const noLinks = { activate: () => {} };
