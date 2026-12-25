<script lang="ts">
  import { t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import Empty from './Empty.svelte';
  import { snapCreate, snapList, type GuestSnapshot, type Machine } from './api.ts';
  import Lack from './Lack.svelte';
  import { snapName, stamp as time } from './state.ts';
  import { manageable, message, track, ui } from './store.svelte.ts';

  let { machine, stamp }: { machine: Machine; stamp: string } = $props();

  const serverId = $derived(machine.serverId);
  const vmid = $derived(machine.vmid);
  let list = $state.raw<GuestSnapshot[] | null>(null);
  let error = $state('');

  // Przy otwarciu i po końcu zadania, nie cyklicznie.
  $effect(() => {
    const [s, v] = [serverId, vmid];
    void stamp;
    let alive = true;
    snapList(s, v).then(
      (l) => {
        if (!alive) return;
        list = [...l].sort((a, b) => (b.time ?? 0) - (a.time ?? 0));
        error = '';
      },
      (e) => {
        if (alive) error = message(e);
      },
    );
    return () => (alive = false);
  });

  function create() {
    const target = { serverId, vmid };
    const name = snapName(new Date(), list?.map((x) => x.name));
    void track(t('Snapshot'), [target], () => snapCreate([target], name));
  }
</script>

<button class="btn sm" disabled={!manageable(machine, 'snapshot')} onclick={create}>
  <Icon name="snap" size={16} />{t('Zrób snapshot')}
</button>
<Lack {machine} actions={['snapshot', 'rollback']} />
{#if error}<p class="err" role="alert">{error}</p>{/if}
{#each list ?? [] as x (x.name)}
  <div class="li">
    <span>
      <b>{x.name}</b>
      <small>
        {x.time === null ? '–' : time(x.time * 1000).slice(0, 16)}{x.vmstate ? `, ${t('z RAM')}` : ''}
      </small>
      {#if x.description}<small>{x.description}</small>{/if}
    </span>
    <button
      class="txt"
      aria-label={t('Przywróć {name}', { name: x.name })}
      disabled={!manageable(machine, 'rollback')}
      onclick={() =>
        (ui.danger = {
          action: { kind: 'snapshotRollback', name: x.name },
          target: { serverId, vmid },
        })}
    >
      {t('Przywróć')}
    </button>
    <button
      class="txt"
      aria-label={t('Usuń {name}', { name: x.name })}
      disabled={!manageable(machine, 'snapshot')}
      onclick={() =>
        (ui.danger = {
          action: { kind: 'snapshotDelete', name: x.name },
          target: { serverId, vmid },
        })}
    >
      {t('Usuń')}
    </button>
  </div>
{:else}
  {#if list}
    <Empty icon="snap" text={t('Brak snapshotów')} />
  {:else if !error}
    <p class="note li" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {/if}
{/each}
