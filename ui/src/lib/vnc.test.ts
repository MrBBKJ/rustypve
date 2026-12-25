import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ConsoleMessage, ConsoleState, Snapshot, VncInput } from './api.ts';
import { desktopPoint, parseFrame, startVnc } from './vnc.ts';

Object.assign(globalThis, { location: { search: '' }, window: {} });
// Atrapa ma stałe zegary: bez `unref` proces testów by nie wyszedł.
const every = setInterval;
globalThis.setInterval = ((f: () => void, ms: number) => every(f, ms).unref()) as typeof setInterval;
const { mock, vncs } = await import('./mock.ts');
const call = <T>(command: string, args: Record<string, unknown> = {}) =>
  mock.invoke(command, args) as Promise<T>;
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

function frame(kind: number, w: number, h: number, bytes = w * h * 4) {
  const buffer = new ArrayBuffer(12 + bytes);
  const v = new DataView(buffer);
  v.setUint8(0, kind);
  v.setUint16(8, w, true);
  v.setUint16(10, h, true);
  return buffer;
}

test('ramka: nagłówek i piksele tylko z pełnej', () => {
  assert.equal(parseFrame(frame(0, 2, 2))?.pixels?.length, 16);
  assert.equal(parseFrame(frame(0, 2, 2, 8))?.pixels, null);
  assert.equal(parseFrame(frame(1, 800, 600, 0))?.w, 800);
  assert.equal(parseFrame(new ArrayBuffer(3)), null);
});

test('mysz: piksel pulpitu w wpasowanym obrazie, także na marginesie', () => {
  const box = { width: 1000, height: 500 };
  // 100x100 w ramce 2:1: skala 5, marginesy po 250.
  assert.deepEqual(desktopPoint(250, 0, box, 100, 100), { x: 0, y: 0 });
  assert.deepEqual(desktopPoint(500, 250, box, 100, 100), { x: 50, y: 50 });
  assert.deepEqual(desktopPoint(0, 999, box, 100, 100), { x: 0, y: 99 });
});

test('sesja: potwierdza każdą ramkę, także przed id i gdy rysowanie zawiedzie', async () => {
  let push!: (m: ConsoleMessage) => void;
  let give!: (id: string) => void;
  const acked: number[] = [];
  const sent: VncInput[][] = [];
  const closed: string[] = [];
  const s = startVnc(
    {
      open: (onMessage) => ((push = onMessage), new Promise((done) => (give = done))),
      input: async (_, events) => void sent.push(events),
      ack: async (_, bytes) => void acked.push(bytes),
      close: async (id) => void closed.push(id),
    },
    {
      frame: (f) => {
        if (f.kind === 9) throw new Error('zła');
      },
      state: () => {},
    },
  );
  push({ kind: 'open' });
  push(frame(0, 2, 2));
  assert.throws(() => push(frame(9, 0, 0, 0)));
  await wait(70);
  assert.deepEqual(acked, []);
  give('1');
  await wait(0);
  assert.deepEqual(acked, [28 + 12]);

  // Ruchy łączone, klawisz wypycha kolejkę od razu.
  s.input({ kind: 'mouseMove', x: 1, y: 1 });
  s.input({ kind: 'mouseMove', x: 2, y: 2 });
  s.input({ kind: 'key', code: 'KeyA', key: 'ą', down: true });
  await wait(0);
  assert.deepEqual(sent, [[{ kind: 'mouseMove', x: 2, y: 2 }, { kind: 'key', code: 'KeyA', key: 'ą', down: true }]]);
  await s.paste('a\r\nb');
  assert.deepEqual(sent.at(-1), [{ kind: 'text', text: 'a\nb' }]);
  await s.close();
  assert.deepEqual(sent.at(-1), [{ kind: 'releaseAll' }]);
  assert.deepEqual(closed, ['1']);
  await assert.rejects(s.paste('x'), /Rozłączono/);
});

test('sesja zamknięta przed id i tak się kończy', async () => {
  let give!: (id: string) => void;
  const closed: string[] = [];
  const s = startVnc(
    {
      open: () => new Promise((done) => (give = done)),
      input: async () => {},
      ack: async () => {},
      close: async (id) => void closed.push(id),
    },
    { frame: () => {}, state: () => {} },
  );
  const done = s.close();
  give('2');
  await done;
  assert.deepEqual(closed, ['2']);
});

test('atrapa VNC: pulpit, potwierdzenia, zerwanie, zamknięcie; terminal tylko dla LXC', async () => {
  const { machines } = await call<Snapshot>('snapshot_get');
  const on = machines.filter((m) => m.status === 'running' && !m.template);
  const vm = on.find((m) => m.kind === 'qemu')!;
  const ct = on.find((m) => m.kind === 'lxc')!;
  const at = { serverId: vm.serverId, vmid: vm.vmid };
  const states: ConsoleState[] = [];
  const sizes: number[] = [];
  const open = () =>
    startVnc(
      {
        open: (onMessage) => call('vnc_open', { ...at, onMessage }),
        input: (id, events) => call('vnc_input', { id, events }),
        ack: (id, bytes) => call('vnc_ack', { id, bytes }),
        close: (id) => call('console_close', { id }),
      },
      { frame: (f) => f.kind === 1 && sizes.push(f.w), state: (s) => states.push(s) },
    );

  const first = open();
  await wait(500);
  assert.deepEqual(sizes, [640]);
  const [v] = vncs.values();
  assert.equal(v.acked, v.sent);
  await first.paste('exit');
  assert.equal(states.at(-1)?.kind, 'closed');
  assert.equal(vncs.size, 0);

  const second = open();
  await wait(300);
  await second.close();
  assert.equal(vncs.size, 0);

  await assert.rejects(call('term_open', { ...at, onMessage: () => {} }));
  const got: ConsoleMessage[] = [];
  const onMessage = (m: ConsoleMessage) => void got.push(m);
  const id = await call('term_open', { serverId: ct.serverId, vmid: ct.vmid, onMessage });
  assert.ok(got.at(-1) instanceof ArrayBuffer);
  await call('console_input', { id, data: 'exit\r' });
  assert.equal((got.at(-1) as ConsoleState).kind, 'closed');
});
