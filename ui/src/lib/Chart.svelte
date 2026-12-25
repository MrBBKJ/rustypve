<script lang="ts">
  import { t } from './i18n.ts';
  import type { ComponentProps } from 'svelte';
  import Plot from './Plot.svelte';

  let { label, now, ...plot }: { now: string } & Omit<ComponentProps<typeof Plot>, 'height'> =
    $props();
</script>

<div class="ch">
  <div><span>{t('{label}, ostatnia godzina', { label })}</span><b>{now}</b></div>
  <Plot {...plot} label={t('{label} teraz {now}', { label, now })} />
</div>
