import path from 'node:path';
import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  root: here,
  plugins: [react()],
  resolve: {
    alias: [
      {
        find: '@synapbench/design-system/styles.css',
        replacement: path.resolve(here, '../../packages/design-system/src/styles/index.css'),
      },
      {
        find: /^@synapbench\/design-system$/,
        replacement: path.resolve(here, '../../packages/design-system/src/index.ts'),
      },
    ],
  },
  build: {
    outDir: path.resolve(here, '../../dist/web'),
    emptyOutDir: true,
  },
  server: {
    port: 5173,
    strictPort: true,
  },
  preview: {
    host: '127.0.0.1',
    port: 4173,
    strictPort: true,
  },
});
