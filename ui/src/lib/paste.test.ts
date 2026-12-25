// Run with `npm run test:ui`.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { cleanPaste, lineCount, takePaste } from './paste.ts';

function paste(data: string | null, bracketedPasteMode: boolean) {
  const out = { pasted: [] as string[], asked: [] as string[], stopped: [] as string[] };
  takePaste(
    {
      clipboardData: data === null ? null : ({ getData: () => data } as unknown as DataTransfer),
      preventDefault: () => out.stopped.push('default'),
      stopPropagation: () => out.stopped.push('propagation'),
    },
    { modes: { bracketedPasteMode }, paste: (t) => out.pasted.push(t) },
    (t) => out.asked.push(t),
  );
  return out;
}

test('ESC ze schowka nie kończy bracketed paste', () => {
  assert.deepEqual(paste('x\x1b[201~polecenie\r', true).pasted, ['x[201~polecenie\r']);
});

test('znikają C0, DEL i C1; zostają Tab, końce linii i reszta tekstu', () => {
  assert.equal(cleanPaste('a\x00\x03\x0b\x1b\x7f\x80\x9b\x9fb'), 'ab');
  assert.equal(cleanPaste('zażółć\t€ 🙂\r\n'), 'zażółć\t€ 🙂\r\n');
});

test('bez bracketed paste kilka linii czeka na zgodę', () => {
  for (const text of ['ls\n', 'ls\r', 'a\r\nb']) {
    const out = paste(text, false);
    assert.deepEqual([out.asked, out.pasted], [[text], []]);
    assert.deepEqual(paste(text, true).pasted, [text]);
  }
  assert.deepEqual(paste('ls -la', false).pasted, ['ls -la']);
  assert.equal(lineCount('a\r\nb\n'), 2);
});

test('zdarzenie nigdy nie dochodzi do xterm', () => {
  for (const data of [null, '', '\x1b', 'ls']) {
    assert.deepEqual(paste(data, true).stopped, ['default', 'propagation']);
  }
});

test('XTerm.svelte podłącza wklejanie w fazie capture i linkHandler', () => {
  const source = readFileSync(new URL('./XTerm.svelte', import.meta.url), 'utf8');
  assert.match(source, /box\.addEventListener\('paste', onpaste, true\)/);
  assert.match(source, /linkHandler: noLinks,/);
});
