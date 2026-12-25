import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ConsoleMessage, ConsoleState } from './api.ts';
import { settingsOf, startSession, type SessionApi } from './terminal.ts';

const tick = () => new Promise((done) => setTimeout(done, 0));

function fake() {
  const calls: unknown[][] = [];
  let send!: (m: ConsoleMessage) => void;
  let resolve!: (id: string) => void;
  let reject!: (e: unknown) => void;
  const api: SessionApi = {
    open: (cols, rows, onMessage) => {
      send = onMessage;
      calls.push(['open', cols, rows]);
      return new Promise((a, b) => ((resolve = a), (reject = b)));
    },
    answer: async (...a) => (calls.push(['answer', ...a]), true),
    input: async (...a) => void calls.push(['input', ...a]),
    resize: async (...a) => void calls.push(['resize', ...a]),
    close: async (...a) => void calls.push(['close', ...a]),
  };
  const states: ConsoleState[] = [];
  const data: string[] = [];
  const session = startSession(api, 80, 24, {
    data: (b) => data.push(new TextDecoder().decode(b)),
    state: (s) => states.push(s),
  });
  return {
    calls,
    states,
    data,
    session,
    send: (m: ConsoleMessage) => send(m),
    id: () => resolve('s1'),
    refuse: (e: unknown) => reject(e),
  };
}

test('wiadomości przed id, odpowiedź i rozmiar czekają na id', async () => {
  const f = fake();
  f.send({ kind: 'hostKey', seen: 'SHA256:a', pinned: null });
  f.send(new TextEncoder().encode('hej').buffer);
  const answered = f.session.answer({ kind: 'trust', fingerprint: 'SHA256:a' });
  f.session.resize(100, 30);
  await tick();
  assert.deepEqual(f.calls, [['open', 80, 24]]);
  f.id();
  assert.equal(await answered, true);
  await tick();
  assert.equal(f.states.length, 1);
  assert.deepEqual(f.data, ['hej']);
  assert.ok(f.calls.some((c) => c[0] === 'resize' && c[2] === 100 && c[3] === 30));
});

test('wejście tylko w otwartej sesji, po kolei i sklejone', async () => {
  const f = fake();
  f.session.input('przed');
  f.send({ kind: 'open' });
  f.session.input('a');
  f.session.input('b');
  f.id();
  await tick();
  assert.deepEqual(f.calls.filter((c) => c[0] === 'input'), [['input', 's1', 'ab']]);
});

test('zamknięcie przed id zamyka po jego otrzymaniu; dalsze wiadomości giną', async () => {
  const f = fake();
  void f.session.close();
  f.send({ kind: 'open' });
  f.id();
  await tick();
  assert.deepEqual(f.calls.at(-1), ['close', 's1']);
  assert.equal(f.states.length, 0);
});

test('błąd otwarcia kończy sesję', async () => {
  const f = fake();
  f.refuse({ kind: 'busy', message: 'Za dużo sesji' });
  await tick();
  assert.deepEqual(f.states, [{ kind: 'closed', message: 'Za dużo sesji' }]);
});

test('settingsOf: tylko host, port i user', () => {
  const profile = { host: ' h ', port: 22, user: 'root', hosts: [], hostKey: null, saved: null };
  assert.deepEqual(settingsOf(profile), { host: 'h', port: 22, user: 'root' });
});
