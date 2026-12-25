// Przy LANG=C WebKitGTK podaje `navigator.language === 'C'`, a uPlot już przy imporcie
// robi z tego `Intl.NumberFormat` i rzuca RangeError. Importować przed uPlot.
try {
  Intl.getCanonicalLocales(navigator.language);
} catch {
  Object.defineProperty(navigator, 'language', { value: 'pl-PL', configurable: true });
}
