import { defineConfig } from 'vite';
import { svelte, vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readFileSync } from 'node:fs';
import { contentSecurityPolicy } from './csp.mjs';

const frontendRoot = fileURLToPath(new URL('.', import.meta.url));
// Box's one version lives in the workspace Cargo.toml.
const workspace = readFileSync(new URL('../../../Cargo.toml', import.meta.url), 'utf8');
const version = /^\[workspace\.package\][^[]*?^version = "([^"]+)"/ms.exec(workspace)?.[1];
if (!version) throw new Error('No [workspace.package] version in Cargo.toml');

export default defineConfig({
  plugins: [svelte({ preprocess: vitePreprocess() }), contentSecurityPolicy()],
  clearScreen: false,
  define: { __BOX_VERSION__: JSON.stringify(version) },
  server: {
    strictPort: true,
    port: 1420,
  },
  // Dev server only. Pre-bundle every dependency the pages and the test page use when the server starts: one found
  // later (the test page's Tauri mocks, the Flows canvas) makes Vite re-bundle and reload the page mid-load, and on a
  // slow CI runner that reload can strand the page half-loaded.
  optimizeDeps: {
    entries: ['index.html', 'dashboard.html', 'pin.html', 'tests/visual.html'],
    include: ['@tauri-apps/api/mocks', '@xyflow/svelte'],
  },
  envPrefix: ['VITE_', 'TAURI_ENV_*'],
  build: {
    // Safari 15 is the oldest target esbuild can lower Svelte 5's destructuring
    // output to. It also matches Arcade Box's maintained macOS baseline.
    target: process.env.TAURI_ENV_PLATFORM === 'windows' ? 'chrome105' : 'safari15',
    minify: !process.env.TAURI_ENV_DEBUG ? 'esbuild' : false,
    sourcemap: Boolean(process.env.TAURI_ENV_DEBUG),
    rollupOptions: {
      input: {
        main: resolve(frontendRoot, 'index.html'),
        dashboard: resolve(frontendRoot, 'dashboard.html'),
        pin: resolve(frontendRoot, 'pin.html'),
      },
    },
  },
});
