<script lang="ts">
  import { t } from './i18n.ts';
  import { untrack } from 'svelte';
  import { machineClone, type MachineRef } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { cloneName, key, validName } from './state.ts';
  import { app, manageable, trackOne } from './store.svelte.ts';

  let { target, onclose }: { target: MachineRef; onclose: () => void } = $props();

  const machine = $derived(app.machines[key(target.serverId, target.vmid)]);
  // Raz: odświeżenie nie podmienia wpisanej nazwy.
  let name = $state(untrack(() => cloneName(machine?.name ?? '')));

  $effect(() => {
    if (!machine) onclose();
  });

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!validName(name)) return;
    const { serverId, vmid } = target;
    const next = name;
    onclose();
    void trackOne(t('Klonowanie'), { serverId, vmid }, () => machineClone(serverId, vmid, next));
  }
</script>

{#if machine}
  <Dialog title={t('Klonuj {name}', { name: machine.name })} narrow {onclose}>
    <form onsubmit={submit}>
      <label class="f">
        <span>{t('Nazwa')}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input class="inp" bind:value={name} autofocus spellcheck="false" autocomplete="off" />
      </label>
      <div class="ft">
        <button type="button" class="btn" onclick={onclose}>{t('Anuluj')}</button>
        <button class="btn y" disabled={!validName(name) || !manageable(machine, 'clone')}>
          {t('Klonuj')}
        </button>
      </div>
    </form>
  </Dialog>
{/if}
