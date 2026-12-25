<script lang="ts">
  import { t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import { notify } from './store.svelte.ts';

  let { text, label }: { text: string; label: string } = $props();
  let box: HTMLPreElement;

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      notify(t('Skopiowano'), 'ok');
    } catch {
      // Zostaje zaznaczone: wystarczy Ctrl C.
      getSelection()?.selectAllChildren(box);
      notify(t('Nie udało się skopiować'), 'bad');
    }
  }
</script>

<div class="cmdh">
  <span>{label}</span>
  <button type="button" class="btn sm" onclick={copy}><Icon name="copy" size={16} />{t('Kopiuj')}</button>
</div>
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<pre class="fp cmd" tabindex="0" bind:this={box}>{text}</pre>
