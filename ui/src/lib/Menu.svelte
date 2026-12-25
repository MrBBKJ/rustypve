<script lang="ts">
  import { t } from './i18n.ts';
  import Icon, { actionIcon, type IconName } from './Icon.svelte';
  import { actionName, connectLabel, hasConsole, isCluster, powerItems, type Need } from './state.ts';
  import {
    able,
    app,
    ask,
    backup,
    connect,
    lack,
    manageable,
    openMachine,
    openConsole,
    setScreen,
    snapshot,
    ui,
  } from './store.svelte.ts';
  import type { ManageAction, MachineRef } from './api.ts';

  // Jedno menu dla całej aplikacji: kafelki i tabele przycinałyby własne.
  let el = $state<HTMLDivElement>();
  let top = $state(0);
  let left = $state(0);
  const machine = $derived(ui.menu ? app.machines[ui.menu.key] : undefined);

  $effect(() => {
    const menu = ui.menu;
    if (!menu || !el) return;
    const at = menu.button.getBoundingClientRect();
    const height = el.offsetHeight;
    const above = at.bottom + height + 8 > innerHeight ? at.top - height - 4 : at.bottom + 4;
    top = Math.max(8, Math.min(above, innerHeight - height - 8));
    left = Math.max(8, at.right - el.offsetWidth);
    // Wyrasta z przycisku, który je otworzył.
    el.style.transformOrigin = `${above < at.top ? 'bottom' : 'top'} right`;
    (el.querySelector<HTMLElement>('button:enabled') ?? el).focus({ preventScroll: true });
  });

  function close(focus = false) {
    if (focus) ui.menu?.button.focus();
    ui.menu = null;
  }

  function run(action: (target: MachineRef) => void) {
    const { serverId, vmid } = machine!;
    close(true);
    action({ serverId, vmid });
  }

  function keydown(e: KeyboardEvent) {
    if (!ui.menu) return;
    if (e.key === 'Escape' || e.key === 'Tab') {
      e.preventDefault();
      close(true);
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const items = [...el!.querySelectorAll<HTMLButtonElement>('button:enabled')];
      if (!items.length) return;
      const i = items.indexOf(document.activeElement as HTMLButtonElement);
      const step = e.key === 'ArrowDown' ? 1 : -1;
      items[i < 0 ? 0 : (i + step + items.length) % items.length].focus();
    }
  }

  function outside(e: PointerEvent) {
    const target = e.target as Element;
    if (ui.menu && !el?.contains(target) && !ui.menu.button.contains(target)) close();
  }
</script>

<svelte:window
  onkeydown={keydown}
  onpointerdown={outside}
  onresize={() => close()}
  onscroll={() => close()}
/>

{#snippet missing(action: Need)}
  {const names = $derived(lack(machine!, action))}
  {#if names.length}<small>{names.join(', ')}</small>{/if}
{/snippet}

{#snippet item(need: ManageAction, icon: IconName, label: string, action: (target: MachineRef) => void, bad = false)}
  <button
    role="menuitem"
    class={{ bad }}
    disabled={!manageable(machine!, need)}
    onclick={() => run(action)}
  >
    <Icon name={icon} size={16} />{label}{@render missing(need)}
  </button>
{/snippet}

{#if ui.menu && machine}
  <div class="menu" role="menu" tabindex="-1" bind:this={el} style:top="{top}px" style:left="{left}px">
    {#if ui.open !== ui.menu.key}
      <button role="menuitem" onclick={() => openMachine(ui.menu!.key)}>
        <Icon name="expand" size={16} />{t('Otwórz')}
      </button>
      <hr />
    {/if}
    {#if hasConsole(machine)}
      <button
        role="menuitem"
        onclick={() => {
          const m = machine;
          close(true);
          openConsole(m);
        }}
      >
        <Icon name="term" size={16} />{t('Konsola')}
      </button>
    {/if}
    {#if connectLabel(machine)}
      <button
        role="menuitem"
        onclick={() => {
          const m = machine;
          close(true);
          connect(m);
        }}
      >
        <Icon name="link" size={16} />{connectLabel(machine)}
      </button>
    {/if}
    {#if hasConsole(machine)}
      <hr />
    {/if}
    {#each powerItems(machine) as action (action)}
      <button
        role="menuitem"
        disabled={!able(machine, action)}
        onclick={() => {
          const m = machine;
          close(true);
          ask(action, [m]);
        }}
      >
        <Icon name={actionIcon[action]} size={16} />{actionName[action]}{@render missing('power')}
      </button>
    {/each}
    {#if !machine.template}
      <hr />
      {@render item('snapshot', 'snap', t('Zrób snapshot'), (t) => snapshot([t]))}
      {@render item('backup', 'copy', t('Zrób kopię'), (t) => backup([t]))}
    {/if}
    {@render item('clone', 'clone', t('Klonuj'), (t) => (ui.clone = t))}
    {#if !machine.template && isCluster(app, machine.serverId) && !lack(machine, 'migrate').length}
      {@render item('migrate', 'move', t('Migruj'), (t) => (ui.migrate = t))}
    {/if}
    {#if !machine.template}
      {@render item('template', 'template', t('Zamień na szablon'), (target) => {
        ui.danger = { action: { kind: 'machineTemplate' }, target };
      })}
    {/if}
    {#if machine.kind === 'qemu' && !machine.template}
      <hr />
      <button
        role="menuitem"
        onclick={() => {
          setScreen(machine);
          close(true);
        }}
      >
        <Icon name={machine.screen ? 'eyeOff' : 'eye'} size={16} />
        {machine.screen ? t('Ukryj ekran') : t('Pokazuj ekran')}
      </button>
    {/if}
    {#if !machine.template}
      <hr />
      {@render item(
        'delete',
        'trash',
        t('Usuń'),
        (target) => {
          ui.danger = { action: { kind: 'machineDelete' }, target };
        },
        true,
      )}
    {/if}
  </div>
{/if}
