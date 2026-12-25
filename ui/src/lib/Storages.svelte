<script lang="ts">
  import { t } from './i18n.ts';
  import Empty from './Empty.svelte';
  import Meter from './Meter.svelte';
  import { percent, size, uniqueStorages } from './state.ts';
  import { app, ui } from './store.svelte.ts';

  const types: Record<string, string> = {
    zfspool: 'ZFS',
    lvmthin: 'LVM-thin',
    lvm: 'LVM',
    dir: t('Katalog'),
    nfs: 'NFS',
    cifs: 'SMB',
    pbs: 'Backup Server',
    btrfs: 'Btrfs',
    rbd: 'Ceph RBD',
    cephfs: 'CephFS',
  };
  const rows = $derived(
    app.servers
      .filter((s) => !ui.server || s.id === ui.server)
      .flatMap((s) =>
        uniqueStorages(app.storages[s.id] ?? []).map((x) => ({
          ...x,
          server: s.name,
          stale: s.state.kind !== 'online',
        })),
      ),
  );
  const connecting = $derived(
    app.servers.some((s) => (!ui.server || s.id === ui.server) && s.state.kind === 'connecting'),
  );
</script>

<div class="page">
  <div class="head"><h1>{t('Magazyny')}</h1></div>
  {#if rows.length}
    <div class="tw">
      <table>
        <thead>
          <tr><th>{t('Nazwa')}</th><th>{t('Serwer')}</th><th>{t('Węzeł')}</th><th>{t('Typ')}</th><th>{t('Zajęte')}</th><th>{t('Użycie')}</th></tr>
        </thead>
        <tbody>
          {#each rows as r (`${r.serverId}/${r.node}/${r.name}`)}
            <tr class={{ stale: r.stale }}>
              <td><b>{r.name}</b></td>
              <td>{r.server}</td>
              <td>{r.shared ? t('Współdzielony') : r.node}</td>
              <td>{types[r.kind] ?? r.kind}</td>
              <td>{r.active ? t('{used} z {total}', { used: size(r.used), total: size(r.total) }) : t('Nieaktywny')}</td>
              <td class="use">
                {#if r.active}<Meter value={percent(r.used, r.total)} />{:else}–{/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if connecting}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {:else}
    <Empty icon="disk" text={t('Brak magazynów')} />
  {/if}
</div>
