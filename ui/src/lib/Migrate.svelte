<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount } from 'svelte';
  import { migrateOptions, type MachineRef, type MigrateOptions } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { key } from './state.ts';
  import { app, manageable, message, ui } from './store.svelte.ts';

  let { target, onclose }: { target: MachineRef; onclose: () => void } = $props();

  const machine = $derived(app.machines[key(target.serverId, target.vmid)]);
  let data = $state.raw<MigrateOptions | null>(null);
  let error = $state('');
  let node = $state('');

  onMount(() => {
    migrateOptions(target.serverId, target.vmid).then(
      (o) => {
        data = o;
        const free = o.nodes.filter((n) => !n.reason);
        if (free.length === 1) node = free[0].node;
      },
      (e) => (error = message(e)),
    );
  });

  $effect(() => {
    if (!machine) onclose();
  });

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!data || !node) return;
    const action = { kind: 'machineMigrate' as const, target: node, running: data.running };
    const ref = { ...target };
    onclose();
    ui.danger = { action, target: ref };
  }
</script>

{#if machine}
  <Dialog title={t('Migruj {name}', { name: machine.name })} narrow {onclose}>
    <form onsubmit={submit}>
      {#if error || data?.reason}
        <p class="err" role="alert">{error || data?.reason}</p>
      {:else if data}
        <fieldset class="f picks">
          <legend>{t('Węzeł')}</legend>
          {#each data.nodes as n (n.node)}
            <label>
              <input type="radio" name="node" value={n.node} bind:group={node} disabled={!!n.reason} />
              {n.node}
              {#if n.reason}<small>{n.reason}</small>{/if}
            </label>
          {/each}
        </fieldset>
      {:else}
        <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
      {/if}
      <div class="ft">
        <button type="button" class="btn" onclick={onclose}>{t('Anuluj')}</button>
        {#if !data?.reason && !error}
          <button class="btn y" disabled={!node || !manageable(machine, 'migrate')}>{t('Dalej')}</button>
        {/if}
      </div>
    </form>
  </Dialog>
{/if}
