import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Same-origin API in production (gateway serves dist/). In dev, proxy to the gateway.
export default defineConfig({
  plugins: [svelte()],
  base: './',
  server: {
    port: 5173,
    proxy: {
      '/api': 'http://127.0.0.1:20200',
      '/v1': 'http://127.0.0.1:20200',
      '/healthz': 'http://127.0.0.1:20200'
    }
  },
  build: { outDir: 'dist', sourcemap: false }
});
