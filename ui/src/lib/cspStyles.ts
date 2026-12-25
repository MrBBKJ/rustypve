// xterm.js wstawia elementy <style>, których CSP bez 'unsafe-inline' nie stosuje.
// Ich treść przenosimy do arkusza konstruowanego: CSSOM nie podlega `style-src`.
export function adoptStyles(root: Element): () => void {
  const sheet = new CSSStyleSheet();
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  const sync = () =>
    sheet.replaceSync(
      Array.from(root.querySelectorAll('style'), (s) => s.textContent ?? '').join('\n'),
    );
  const observer = new MutationObserver((list) => {
    // Wypisywanie też zmienia DOM (renderer bez WebGL): tylko zmiany w <style>.
    const styled = list.some(
      (m) =>
        m.target.nodeName === 'STYLE' ||
        m.target.parentNode?.nodeName === 'STYLE' ||
        [...m.addedNodes, ...m.removedNodes].some((n) => n.nodeName === 'STYLE'),
    );
    if (styled) sync();
  });
  observer.observe(root, { subtree: true, childList: true, characterData: true });
  sync();
  return () => {
    observer.disconnect();
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
  };
}
