import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { About, ConsoleMessage, ConsoleState, SshProfile, SshTarget, UpdateStatus } from './api.ts';

Object.assign(globalThis, { location: { search: '?pusto' }, window: {} });
// Atrapa ma stałe zegary: bez `unref` proces testów by nie wyszedł.
const every = setInterval;
globalThis.setInterval = ((f: () => void, ms: number) => every(f, ms).unref()) as typeof setInterval;
const { mock } = await import('./mock.ts');
const call = <T>(command: string, args: Record<string, unknown>) =>
  mock.invoke(command, args) as Promise<T>;

test('atrapa SSH: klucz hosta przed hasłem, zapamiętany sekret, zmieniony klucz', async () => {
  const target: SshTarget = { kind: 'node', serverId: 'x', node: 'pve' };
  const states: ConsoleState[] = [];
  const onMessage = (m: ConsoleMessage) => void (m instanceof ArrayBuffer || states.push(m));
  const open = () => call<string>('ssh_open', { target, run: { kind: 'shell' }, onMessage });

  let id = await open();
  const key = states.at(-1);
  assert.equal(key?.kind, 'hostKey');
  await call('console_answer', { id, answer: { kind: 'trust', fingerprint: (key as { seen: string }).seen } });
  assert.deepEqual(states.at(-1), { kind: 'auth', rejected: false });
  await call('console_answer', { id, answer: { kind: 'password', password: 'zle', remember: true } });
  assert.deepEqual(states.at(-1), { kind: 'auth', rejected: true });
  await call('console_answer', { id, answer: { kind: 'password', password: 'x', remember: true } });
  assert.equal(states.at(-1)?.kind, 'open');
  await call('console_close', { id });

  assert.equal((await call<SshProfile>('ssh_profile', { target })).saved, 'password');
  await call('ssh_save', { target, settings: { host: 'inny', port: 22, user: 'root' } });
  id = await open();
  const changed = states.at(-1) as { kind: string; pinned: string | null };
  assert.equal(changed.kind, 'hostKey');
  assert.ok(changed.pinned);
  await call('console_close', { id });
});

test('atrapa „O programie”: wersje i każdy wynik sprawdzenia', async () => {
  const about = await call<About>('about_get', {});
  assert.ok(about.version);
  const check = async (search: string) => {
    Object.assign(location, { search });
    return call<UpdateStatus>('update_check', {});
  };
  assert.equal((await check('?aktualizacja=aktualna')).kind, 'upToDate');
  assert.equal((await check('?aktualizacja=nieustawiona')).kind, 'notConfigured');
  assert.equal((await check('?pusto')).kind, 'available');
  await assert.rejects(check('?aktualizacja=blad'));
  await call('update_open', {});
});
