import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

test('uPlot wczytuje się przy navigator.language = C', async () => {
  const set = (name: string, value: unknown) =>
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  set('window', globalThis);
  set('document', {});
  set('navigator', Object.create({ language: 'C' }));
  set('devicePixelRatio', 1);
  set('matchMedia', () => ({ addEventListener() {}, removeEventListener() {} }));
  set('addEventListener', () => {});
  set('dispatchEvent', () => true);
  set('CustomEvent', class {});

  await import('./lang.ts');
  await import('uplot');
  assert.equal(navigator.language, 'pl-PL');
});

test('main.ts importuje lang.ts jako pierwszy', () => {
  const main = readFileSync(new URL('../main.ts', import.meta.url), 'utf8');
  assert.equal(main.match(/^import .*$/m)?.[0], "import './lib/lang.ts';");
});
