<script lang="ts">
  import type { Machine } from './api.ts';
  import Icon, { machineIcon } from './Icon.svelte';
  import { isWindows, osLabel, statusText } from './state.ts';
  import { shotOf } from './screens.svelte.ts';
  import { taskOf } from './store.svelte.ts';

  // Obraz konsoli, a dopóki go nie ma: znak systemu.
  let { machine }: { machine: Machine } = $props();
  const on = $derived(machine.status === 'running');
  const task = $derived(taskOf(machine));
  const busy = $derived(on && (machine.paused || !!machine.lock || !!task));
  // Znak Windows mówi sam za siebie.
  const text = $derived(
    busy ? statusText(machine, task) : isWindows(machine) ? '' : osLabel(machine),
  );
  const shot = $derived(shotOf(machine));
  const draw = (canvas: HTMLCanvasElement) => {
    if (!shot) return;
    [canvas.width, canvas.height] = [shot.width, shot.height];
    canvas
      .getContext('2d', { alpha: false })!
      .putImageData(new ImageData(shot.pixels, shot.width, shot.height), 0, 0);
  };
</script>

{#if shot}
  <canvas class="shot" aria-hidden="true" {@attach draw}></canvas>
{/if}
{#if !shot || busy}
  <span class={['mark', { over: !!shot, win: on && isWindows(machine), idle: !on }]}>
    <Icon
      name={machineIcon(machine)}
      size={40}
    />
    {#if text}<span>{text}</span>{/if}
  </span>
{/if}
