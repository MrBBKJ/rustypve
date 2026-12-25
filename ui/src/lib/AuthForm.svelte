<script lang="ts">
  import { onDestroy } from 'svelte';
  import type { ConsoleAnswer } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { message } from './store.svelte.ts';

  let {
    state: auth,
    title,
    answer,
    oncancel,
  }: {
    /** Każde pytanie to nowy obiekt. */
    state: { rejected: boolean };
    title: string;
    answer: (a: ConsoleAnswer) => Promise<boolean>;
    oncancel: () => void;
  } = $props();

  // Hasła żyją tylko w polach: czytane przy wysłaniu i od razu czyszczone.
  let password: HTMLInputElement;
  let passphrase: HTMLInputElement;
  let remember = $state(false);
  let busy = $state(false);
  let error = $state('');

  $effect(() => {
    void auth;
    busy = false;
  });

  onDestroy(() => {
    if (password) password.value = '';
    if (passphrase) passphrase.value = '';
  });

  async function send(a: ConsoleAnswer) {
    busy = true;
    error = '';
    try {
      if (!(await answer(a))) busy = false;
    } catch (e) {
      error = message(e);
      busy = false;
    }
  }

  function withPassword(event: SubmitEvent) {
    event.preventDefault();
    const value = password.value;
    password.value = '';
    if (value && !busy) void send({ kind: 'password', password: value, remember });
  }

  function withKey(event: SubmitEvent) {
    event.preventDefault();
    const value = passphrase.value;
    passphrase.value = '';
    if (!busy) void send({ kind: 'keyFile', passphrase: value || null, remember });
  }
</script>

<Dialog {title} narrow onclose={oncancel}>
  {#if auth.rejected}<p class="err" role="alert">Odrzucone</p>{/if}
  <form onsubmit={withPassword}>
    <label class="f">
      <span>Hasło</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input class="inp" type="password" bind:this={password} autocomplete="off" autofocus />
    </label>
    <button class="btn y" disabled={busy}>Zaloguj</button>
  </form>
  <hr />
  <form onsubmit={withKey}>
    <label class="f">
      <span>Hasło klucza</span>
      <input class="inp" type="password" bind:this={passphrase} autocomplete="off" />
    </label>
    <button class="btn" disabled={busy}>Plik klucza</button>
  </form>
  <label class="sw"><span>Zapamiętaj</span><input type="checkbox" bind:checked={remember} /></label>
  {#if error}<p class="err" role="alert">{error}</p>{/if}
  <div class="ft">
    <button class="btn" onclick={oncancel}>Anuluj</button>
  </div>
</Dialog>
