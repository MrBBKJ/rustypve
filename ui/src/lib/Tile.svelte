<script lang="ts">
  import { t } from './i18n.ts';
  import { doneFlash } from './flash.svelte.ts';
  import type { Machine } from './api.ts';
  import Dots from './Dots.svelte';
  import Led from './Led.svelte';
  import Screen from './Screen.svelte';
  import { onScreen } from './screens.svelte.ts';
  import { isScreen, key, osLabel, percent, statusText } from './state.ts';
  import { openMachine, taskOf } from './store.svelte.ts';

  // Ekran i kafel bez ekranu mają ten sam rozmiar i podpis; różni je tylko tło.
  let { machine }: { machine: Machine } = $props();
  const task = $derived(taskOf(machine));
  const open = () => openMachine(key(machine.serverId, machine.vmid));
  const cpu = $derived(percent(machine.cpu, 1));
  const ram = $derived(percent(machine.mem, machine.maxmem));
</script>

<div class="tile">
  <button
    class={['scr', { plain: !isScreen(machine) }]}
    aria-label="{t('Otwórz {name}', { name: machine.name })}, {osLabel(machine)}, {statusText(machine, task)}"
    title={osLabel(machine)}
    onclick={open}
    {@attach onScreen(() => machine)}
  >
    <Screen {machine} />
  </button>
  <div class="cap" {@attach doneFlash(() => !!machine.lock || !!task)}>
    <Led {machine} />
    <button class="nm" onclick={open}>
      <b title={machine.name}>{machine.name}</b>
      {#if machine.status === 'running'}
        <small class="use2">
          <span class={{ hot: cpu > 84 }}>CPU {cpu}%</span>
          <span class={{ hot: ram > 84 }}>RAM {ram}%</span>
        </small>
      {:else}
        <small>{statusText(machine, task)}</small>
      {/if}
    </button>
    <Dots {machine} />
  </div>
</div>
