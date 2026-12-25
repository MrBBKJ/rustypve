<script module lang="ts">
  /** Ostatnie kliknięcie; WebKit nie daje przyciskom fokusu od myszy. */
  let press = { x: 0, y: 0, at: 0 };
  addEventListener(
    'pointerdown',
    (e) => (press = { x: e.clientX, y: e.clientY, at: e.timeStamp }),
    true,
  );
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    title,
    busy = false,
    narrow = false,
    bare = false,
    onclose,
    children,
  }: {
    title: string;
    busy?: boolean;
    narrow?: boolean;
    /** Bez widocznego nagłówka (paleta). */
    bare?: boolean;
    onclose: () => void;
    children: Snippet;
  } = $props();

  const id = $props.id();
  let el: HTMLDialogElement;
  let gone = false;

  $effect(() => {
    const before = document.activeElement as HTMLElement | null;
    el.showModal();
    // Okno wyrasta od miejsca, z którego je otwarto: kliknięcie albo element z fokusem.
    let from = performance.now() - press.at < 1000 ? press : null;
    if (!from && before && before !== document.body) {
      const r = before.getBoundingClientRect();
      from = { x: r.x + r.width / 2, y: r.y + r.height / 2, at: 0 };
    }
    if (from) {
      const box = el.getBoundingClientRect();
      el.style.transformOrigin = `${from.x - box.x}px ${from.y - box.y}px`;
    }
    return () => {
      gone = true;
      el.close();
      if (before?.isConnected) before.focus();
    };
  });
</script>

<dialog
  bind:this={el}
  class={{ narrow, bare }}
  aria-labelledby={id}
  oncancel={(e) => {
    e.preventDefault();
    if (!busy) onclose();
  }}
  onclose={() => {
    // Drugie Esc potrafi zamknąć okno mimo `preventDefault`.
    if (gone || el.open) return;
    if (busy) el.showModal();
    else onclose();
  }}
>
  <h2 {id} class={{ sr: bare }}>{title}</h2>
  {@render children()}
</dialog>
