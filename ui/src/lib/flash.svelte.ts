import type { Attachment } from 'svelte/attachments';

/**
 * `{@attach doneFlash(() => zajęte)}`: rozświetlenie tylko przy przejściu z „zajęte” w „wolne”,
 * więc nie przy pierwszym wczytaniu ani przy kolejnych odpytaniach.
 */
export const doneFlash =
  (busy: () => boolean): Attachment<HTMLElement> =>
  (node) => {
    let was = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    $effect(() => {
      const now = busy();
      if (was === now) return;
      clearTimeout(timer);
      delete node.dataset.done;
      if (was) {
        node.dataset.done = '';
        timer = setTimeout(() => delete node.dataset.done, 1000);
      }
      was = now;
    });
    return () => clearTimeout(timer);
  };
