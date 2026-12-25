// Język interfejsu. Kluczem jest tekst polski; angielski w en.ts.
// Zmiana języka przeładowuje okno, więc teksty mogą powstawać przy imporcie modułów.
import { en } from './en.ts';

export type Lang = 'pl' | 'en';

function read(): Lang {
  // Testy w Node: zawsze polski.
  if (typeof document === 'undefined' || typeof localStorage === 'undefined') return 'pl';
  const saved = localStorage.getItem('lang');
  if (saved === 'pl' || saved === 'en') return saved;
  return navigator.language.startsWith('pl') ? 'pl' : 'en';
}

export const lang: Lang = read();
/** Dla dat i liczb. */
export const locale = lang === 'en' ? 'en-GB' : 'pl-PL';

/** `t('Wersja {v}', { v })` */
export function t(pl: string, vars?: Record<string, string | number>): string {
  const text = lang === 'en' ? en[pl] || pl : pl;
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (all, name) => String(vars[name] ?? all));
}

export function setLang(next: Lang) {
  localStorage.setItem('lang', next);
  location.reload();
}
