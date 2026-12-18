import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vitest/config';

const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  resolve: {
    alias: {
      '@synapbench/design-system': path.resolve(here, 'packages/design-system/src/index.ts'),
    },
  },
  test: {
    environment: 'jsdom',
    include: [
      'packages/*/tests/**/*.test.ts',
      'packages/*/tests/**/*.test.tsx',
      'apps/*/tests/**/*.test.ts',
      'apps/*/tests/**/*.test.tsx',
    ],
    globals: false,
  },
});
