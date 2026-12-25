<script lang="ts">
  import { t } from './i18n.ts';
  import { doneFlash } from './flash.svelte.ts';
  import type { Machine } from './api.ts';
  import Dots from './Dots.svelte';
  import Led from './Led.svelte';
  import Meter from './Meter.svelte';
  import { key, osLabel, percent, size, statusText } from './state.ts';
  import { openMachine, taskOf, ui } from './store.svelte.ts';

  let { machines, server }: { machines: Machine[]; server: string } = $props();

  const rows = $derived(machines.filter((m) => !m.template));
  const picked = $derived(rows.filter((m) => ui.picked[key(m.serverId, m.vmid)]));

  function pickAll(on: boolean) {
    for (const m of rows) ui.picked[key(m.serverId, m.vmid)] = on;
  }
</script>

<div class="tw">
  <table class="list" aria-label={t('Maszyny: {name}', { name: server })}>
    <thead>
      <tr>
        <th class="chk">
          {#if rows.length}
            <input
              type="checkbox"
              aria-label={t('Zaznacz wszystkie: {name}', { name: server })}
              checked={picked.length === rows.length}
              indeterminate={picked.length > 0 && picked.length < rows.length}
              onchange={(e) => pickAll(e.currentTarget.checked)}
            />
          {/if}
        </th>
        <th>{t('Nazwa')}</th><th class="state">{t('Stan')}</th><th class="os narrow-hide">{t('System')}</th><th class="use">CPU</th><th class="use">RAM</th>
        <th class="size wide">{t('Dysk')}</th><th class="addr wide">{t('Adres')}</th><th class="more"><span class="sr">{t('Menu')}</span></th>
      </tr>
    </thead>
    <tbody>
      {#each machines as m (key(m.serverId, m.vmid))}
        {const on = $derived(m.status === 'running')}
        <tr {@attach doneFlash(() => !!m.lock || !!taskOf(m))}>
          <td class="chk">
            {#if !m.template}
              <input
                type="checkbox"
                aria-label={t('Zaznacz {name}', { name: m.name })}
                checked={!!ui.picked[key(m.serverId, m.vmid)]}
                onchange={(e) => (ui.picked[key(m.serverId, m.vmid)] = e.currentTarget.checked)}
              />
            {/if}
          </td>
          <td>
            <button class="lk" onclick={() => openMachine(key(m.serverId, m.vmid))}>{m.name}</button>
            <small>{m.kind === 'lxc' ? 'LXC' : 'VM'} {m.vmid}</small>
          </td>
          <td><span class="st"><Led machine={m} />{statusText(m, taskOf(m))}</span></td>
          <td class="narrow-hide">{osLabel(m)}</td>
          <td class="use">{#if on}<Meter value={percent(m.cpu, 1)} />{:else}–{/if}</td>
          <td class="use">{#if on}<Meter value={percent(m.mem, m.maxmem)} />{:else}–{/if}</td>
          <td class="wide">{size(m.maxdisk)}</td>
          <td class="wide">{m.ips[0] ?? '–'}</td>
          <td><Dots machine={m} /></td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
