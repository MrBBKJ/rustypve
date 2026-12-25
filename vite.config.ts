import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  root: 'ui',
  plugins: [svelte({ configFile: false })],
  clearScreen: false,
  // Tylko tryb deweloperski i tylko ten komputer.
  server: { host: 'localhost', port: 1430, strictPort: true },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    // CSP nie pozwala na fonty wpisane w CSS (data:).
    assetsInlineLimit: (file) => (file.endsWith('.woff2') ? false : undefined),
  },
});
