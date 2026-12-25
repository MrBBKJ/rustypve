<script lang="ts">
  import { t } from './i18n.ts';
  import type { Machine } from './api.ts';
  import Icon from './Icon.svelte';
  import { key } from './state.ts';
  import { ui } from './store.svelte.ts';

  let { machine }: { machine: Machine } = $props();
  const id = $derived(key(machine.serverId, machine.vmid));
</script>

<!-- Szablon: tylko klonowanie. -->
{#if !machine.template || machine.manage?.includes('clone')}
  <button
    class="dot"
    data-menu={id}
    aria-label={t('Więcej: {name}', { name: machine.name })}
    aria-haspopup="menu"
    aria-expanded={ui.menu?.key === id}
    onclick={(e) => (ui.menu = ui.menu?.key === id ? null : { key: id, button: e.currentTarget })}
  >
    <Icon name="dots" />
  </button>
{/if}
