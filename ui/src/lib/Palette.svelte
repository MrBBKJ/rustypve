<script lang="ts">
  import { t } from './i18n.ts';
  import Empty from './Empty.svelte';
  import Dialog from './Dialog.svelte';
  import { actionName, hasConsole, key, osLabel, powerItems, words } from './state.ts';
  import {
    able,
    app,
    ask,
    openConsole,
    openMachine,
    setScreen,
    show,
    toggleTheme,
    ui,
    type View,
  } from './store.svelte.ts';

  let { onclose, onadd }: { onclose: () => void; onadd: () => void } = $props();

  type Hit = { id: string; verb: string; name: string; info: string; text: string; run: () => void };

  let query = $state('');
  let at = $state(0);
  const listId = $props.id();

  const hits = $derived.by(() => {
    const names = new Map(app.servers.map((s) => [s.id, s.name]));
    const out: Hit[] = [];
    const add = (verb: string, name: string, info: string, run: () => void, id = verb + name) =>
      out.push({ id, verb, name, info, text: `${verb} ${name} ${info}`, run });
    const q = query.trim();
    for (const m of Object.values(app.machines)) {
      const k = key(m.serverId, m.vmid);
      const info = `${osLabel(m)}, ${names.get(m.serverId)}`;
      add(t('Otwórz'), m.name, info, () => openMachine(k), `open ${k}`);
      if (q) {
        for (const a of powerItems(m).filter((a) => able(m, a))) {
          add(actionName[a], m.name, info, () => ask(a, [m]), `${a} ${k}`);
        }
      }
      if (q && hasConsole(m)) add(t('Konsola'), m.name, info, () => openConsole(m), `console ${k}`);
      if (q && m.kind === 'qemu' && !m.template) {
        const verb = m.screen ? t('Ukryj ekran') : t('Pokazuj ekran');
        add(verb, m.name, info, () => setScreen(m), `screen ${k}`);
      }
    }
    const views: [View, string][] = [
      ['vms', t('Maszyny')],
      ['store', t('Magazyny')],
      ['img', t('Obrazy')],
      ['net', t('Sieć')],
      ['copy', t('Kopie')],
      ['task', t('Zadania')],
    ];
    for (const [view, name] of views) add(t('Przejdź'), name, '', () => show(view));
    add(t('Nowa'), t('maszyna'), '', () => (ui.newMachine = {}));
    add(t('Dodaj'), t('serwer'), '', onadd);
    add(t('Zmień'), t('motyw'), '', toggleTheme);
    return out.filter((h) => !q || words(q, h.text)).slice(0, 8);
  });
  const active = $derived(Math.min(at, Math.max(0, hits.length - 1)));

  function run(hit: Hit) {
    onclose();
    hit.run();
  }

  function keydown(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const step = e.key === 'ArrowDown' ? 1 : -1;
      at = (active + step + hits.length) % (hits.length || 1);
    } else if (e.key === 'Enter' && hits[active]) {
      e.preventDefault();
      run(hits[active]);
    }
  }
</script>

<Dialog title={t('Szukaj')} bare {onclose}>
  <!-- svelte-ignore a11y_autofocus -->
  <input
    class="inp pq"
    bind:value={query}
    oninput={() => (at = 0)}
    onkeydown={keydown}
    autofocus
    autocomplete="off"
    spellcheck="false"
    placeholder={t('Szukaj')}
    role="combobox"
    aria-label={t('Szukaj')}
    aria-expanded="true"
    aria-controls={listId}
    aria-activedescendant={hits[active] ? `${listId}-${active}` : undefined}
  />
  <div id={listId} role="listbox" aria-label={t('Wyniki')}>
    {#each hits as h, i (h.id)}
      <button
        id="{listId}-{i}"
        class={['hit', { on: i === active }]}
        role="option"
        aria-selected={i === active}
        tabindex="-1"
        onclick={() => run(h)}
      >
        <b>{h.verb}</b><span>{h.name}</span><small>{h.info}</small>
      </button>
    {:else}
      <Empty icon="find" text={t('Nic nie pasuje')} />
    {/each}
  </div>
</Dialog>
