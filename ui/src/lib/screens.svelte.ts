// Obrazy ekranów na kafelkach. Tylko w pamięci okna.
import { SvelteMap } from 'svelte/reactivity';
import { screensOpen, screensVisible, type Machine, type MachineRef } from './api.ts';
import { isScreen, key, parseShot, type Shot, type State } from './state.ts';

/** Ostatni obraz po kluczu maszyny. */
export const shots = new SvelteMap<string, Shot>();

const visible = new Map<Element, MachineRef>();
let timer: ReturnType<typeof setTimeout> | undefined;
let sent = '[]';
let opened: Promise<void> | undefined;

function report() {
  timer = undefined;
  const list = document.hidden ? [] : [...visible.values()];
  const now = JSON.stringify(list);
  if (now === sent) return;
  sent = now;
  // Bez obrazów zostają znaki systemów; następna zmiana widoku próbuje znowu.
  opened
    ?.then(() => screensVisible(list))
    .catch(() => (sent = ''));
}

/** Przewijanie i filtrowanie zgłaszane razem. */
const soon = () => (timer ??= setTimeout(report, 200));

export function openScreens() {
  if (opened) return;
  opened = screensOpen((message) => {
    const shot = parseShot(message);
    if (shot) shots.set(shot.key, shot);
  });
  opened.catch(() => {});
  document.addEventListener('visibilitychange', soon);
}

/** Zatrzymana albo usunięta: stary obraz nie może wrócić po następnym starcie. */
export function pruneShots(app: State) {
  for (const k of shots.keys()) if (app.machines[k]?.status !== 'running') shots.delete(k);
}

const observer = new IntersectionObserver((entries) => {
  for (const e of entries) {
    const target = targets.get(e.target);
    if (e.isIntersecting && target) visible.set(e.target, target);
    else visible.delete(e.target);
  }
  soon();
});
const targets = new WeakMap<Element, MachineRef>();

/** Kafelek z ekranem: obraz przychodzi, dopóki go widać. */
export function onScreen(machine: () => Machine) {
  return (el: HTMLElement) => {
    // Wartości proste: `machine` podmienia się przy każdym odświeżeniu.
    const on = $derived(isScreen(machine()));
    const serverId = $derived(machine().serverId);
    const vmid = $derived(machine().vmid);
    $effect(() => {
      if (!on) return;
      targets.set(el, { serverId, vmid });
      observer.observe(el);
      return () => {
        observer.unobserve(el);
        visible.delete(el);
        soon();
      };
    });
  };
}

export const shotOf = (m: Machine) => (isScreen(m) ? shots.get(key(m.serverId, m.vmid)) : undefined);
