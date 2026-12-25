<script lang="ts">
  import { t } from './i18n.ts';
  import Plot from './Plot.svelte';

  let {
    label = '',
    value,
    of = '',
    chart,
  }: {
    label?: string;
    value: number;
    of?: string;
    /** Ostatnia godzina zamiast paska; wartości w procentach. */
    chart?: { time: number[]; values: (number | null)[]; color: '--link' | '--ok' };
  } = $props();
</script>

<div class={['mt', { hour: chart }]}>
  <span>{label} <b class={{ hot: value > 84 }}>{value}%</b>{of ? ` ${t('z {total}', { total: of })}` : ''}</span>
  {#if chart}
    <Plot {...chart} max={100} height={34} label={t('{label}, ostatnia godzina', { label })} />
  {:else}
    <span class="bar"><i class={{ h: value > 84 }} style:transform="scaleX({value / 100})"></i></span>
  {/if}
</div>
