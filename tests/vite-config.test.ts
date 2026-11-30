import { expect, test } from 'vitest';
import viteConfig from '../vite.config';

test('development dependency scanning starts only at the application page', () => {
  expect(viteConfig.optimizeDeps?.entries).toEqual(['index.html']);
});

test('development watcher skips local setup dependencies and packaged releases', () => {
  expect(viteConfig.server?.watch?.ignored).toEqual(expect.arrayContaining([
    '**/.deps/**',
    '**/release/**',
  ]));
});
