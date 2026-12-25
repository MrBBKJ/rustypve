<script lang="ts">
  import uPlot from 'uplot';
  import { ui } from './store.svelte.ts';

  let {
    label,
    time,
    values,
    max,
    color,
    height = 58,
  }: {
    /** Dla czytnika. */
    label: string;
    time: number[];
    values: (number | null)[];
    max: number;
    /** Nazwa zmiennej CSS. */
    color: '--link' | '--ok';
    height?: number;
  } = $props();

  let box: HTMLDivElement;
  let plot = $state.raw<uPlot | null>(null);

  $effect(() => {
    // Płótno nie zna `var(--…)`: po zmianie motywu rysujemy od nowa.
    void ui.theme;
    const stroke = getComputedStyle(document.documentElement).getPropertyValue(color).trim();
    const chart = new uPlot(
      {
        width: box.clientWidth || 300,
        height,
        padding: [2, 0, 2, 0],
        cursor: { show: false },
        legend: { show: false },
        axes: [{ show: false }, { show: false }],
        scales: { y: { range: () => [0, top] } },
        series: [{}, { stroke, width: 2, fill: `${stroke}33`, points: { show: false } }],
      },
      [[], []],
      box,
    );
    const watch = new ResizeObserver(() => {
      if (box.clientWidth) chart.setSize({ width: box.clientWidth, height });
    });
    watch.observe(box);
    plot = chart;
    return () => {
      watch.disconnect();
      chart.destroy();
    };
  });

  let top = 1;
  $effect(() => {
    top = max || 1;
    plot?.setData([time, values]);
  });
</script>

<div class="plot" bind:this={box} role="img" aria-label={label}></div>
