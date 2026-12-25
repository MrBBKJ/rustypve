<script lang="ts">
  import type { Machine } from './api.ts';
  import { taskOf } from './store.svelte.ts';

  let { machine }: { machine: Machine } = $props();
</script>

<span class={['led', { x: machine.status !== 'running', busy: !!machine.lock || !!taskOf(machine) }]} aria-hidden="true"
></span>
