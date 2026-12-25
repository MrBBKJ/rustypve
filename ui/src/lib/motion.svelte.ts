// Ruch zakładek: przesuwane podświetlenie i krótkie wejście treści.
// Przez `element.animate` i CSSOM, więc CSP bez 'unsafe-inline' tego nie blokuje.

const ease = 'cubic-bezier(0.2, 0.8, 0.2, 1)';
const still = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/** Jedno podświetlenie dla paska; wędruje pod przycisk z `aria-pressed` albo `aria-current`. */
export function slider(bar: HTMLElement) {
  const mark = document.createElement('i');
  mark.className = 'ind';
  mark.setAttribute('aria-hidden', 'true');
  bar.prepend(mark);
  bar.classList.add('slides');
  let last: Element | null = null;
  let at = '';

  function place() {
    const on = bar.querySelector<HTMLElement>(
      ':scope > [aria-pressed="true"], :scope > [aria-current="page"]',
    );
    mark.hidden = !on;
    const box = on ? [on.offsetLeft, on.offsetTop, on.offsetWidth, on.offsetHeight] : [];
    // Nic nowego: trwający ruch dobiega końca.
    if (on === last && box.join() === at) return;
    // Przejście CSS, nie `animate`: WebKitGTK po końcu animacji bywa, że cofa ją na jedną klatkę.
    // Kolejny klik rusza z miejsca, w którym podświetlenie właśnie jest.
    mark.style.setProperty('transition', on && last && on !== last ? `all 170ms ${ease}` : 'none');
    last = on;
    at = box.join();
    ['left', 'top', 'width', 'height'].forEach((name, i) => {
      if (on) mark.style.setProperty(name, `${box[i]}px`);
    });
  }

  const changes = new MutationObserver(() => {
    watch();
    place();
  });
  const sizes = new ResizeObserver(place);
  const watch = () => {
    for (const child of bar.children) if (child !== mark) sizes.observe(child);
  };
  changes.observe(bar, {
    subtree: true,
    childList: true,
    characterData: true,
    attributeFilter: ['aria-pressed', 'aria-current'],
  });
  sizes.observe(bar);
  watch();
  place();
  return () => {
    changes.disconnect();
    sizes.disconnect();
    mark.remove();
  };
}

/**
 * Treść po zmianie zakładki wchodzi od strony przełączenia. Element zostaje ten sam,
 * więc nic w środku nie startuje od nowa (konsola nie łączy się ponownie).
 */
export function entering(index: () => number, axis: 'X' | 'Y' = 'X') {
  return (el: HTMLElement) => {
    let before: number | undefined;
    $effect(() => {
      const now = index();
      // Przy dużej konsoli (`position: fixed`) `transform` przodka przesunąłby ją na chwilę.
      if (before !== undefined && now !== before && !still() && !el.querySelector('.term')) {
        el.animate(
          [
            { opacity: 0, transform: `translate${axis}(${now > before ? 8 : -8}px)` },
            { opacity: 1, transform: 'none' },
          ],
          { duration: 130, easing: ease },
        );
      }
      before = now;
    });
  };
}
