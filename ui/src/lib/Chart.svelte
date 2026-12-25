<script lang="ts">
  import type { ComponentProps } from 'svelte';
  import Plot from './Plot.svelte';

  let { label, now, ...plot }: { now: string } & Omit<ComponentProps<typeof Plot>, 'height'> =
    $props();
</script>

<div class="ch">
  <div><span>{label}, ostatnia godzina</span><b>{now}</b></div>
  <Plot {...plot} label="{label} teraz {now}" />
</div>
