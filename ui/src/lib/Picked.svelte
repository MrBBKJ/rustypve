<script lang="ts">
  import { t } from './i18n.ts';
  import Icon, { actionIcon } from './Icon.svelte';
  import type { Machine, PowerAction } from './api.ts';
  import { key } from './state.ts';
  import { able, ask, backup, lack, manageable, snapshot, ui } from './store.svelte.ts';

  let { machines }: { machines: Machine[] } = $props();

  // Tylko widoczne: ukryte filtrem nie biorą udziału w akcji.
  const rows = $derived(machines.filter((m) => !m.template));
  const picked = $derived(rows.filter((m) => ui.picked[key(m.serverId, m.vmid)]));
  const bulk: [PowerAction, string][] = [
    ['start', t('Uruchom')],
    ['shutdown', t('Wyłącz')],
  ];
  const manage = [
    ['snapshot', t('Zrób snapshot'), snapshot],
    ['backup', t('Zrób kopię'), backup],
  ] as const;
  const missing = $derived([
    ...new Set(
      picked.flatMap((m) => [...lack(m, 'power'), ...lack(m, 'snapshot'), ...lack(m, 'backup')]),
    ),
  ]);

  function pickAll() {
    for (const m of rows) ui.picked[key(m.serverId, m.vmid)] = true;
  }
</script>

{#if picked.length}
  <div class="pick" role="group" aria-label={t('Zaznaczone')}>
    <b>{t('Zaznaczone: {n}', { n: picked.length })}</b>
    {#each bulk as [action, label] (action)}
      {const targets = $derived(picked.filter((m) => able(m, action)))}
      <button class="btn sm" disabled={!targets.length} onclick={() => ask(action, targets, true)}>
        <Icon name={actionIcon[action]} size={16} />{label}
      </button>
    {/each}
    {#each manage as [action, label, run] (action)}
      {const targets = $derived(picked.filter((m) => manageable(m, action)))}
      <button
        class="btn sm"
        disabled={!targets.length}
        onclick={() =>
          run(
            targets.map(({ serverId, vmid }) => ({ serverId, vmid })),
            true,
          )}
      >
        <Icon name={action === 'snapshot' ? 'snap' : 'copy'} size={16} />{label}
      </button>
    {/each}
    {#if picked.length < rows.length}
      <button class="lk" onclick={pickAll}>{t('Zaznacz wszystkie')}</button>
    {/if}
    <button class="lk" onclick={() => (ui.picked = {})}>{t('Odznacz')}</button>
    {#if missing.length}<span class="err">{t('Brak uprawnienia: {names}', { names: missing.join(', ') })}</span>{/if}
  </div>
{/if}
