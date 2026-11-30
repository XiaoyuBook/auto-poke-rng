import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { fileURLToPath } from 'node:url';

export default defineConfig({
  base: './',
  plugins: [react()],
  clearScreen: false,
  // This shared module is also required by Electron. Convert its CommonJS
  // exports for the browser in dev, just as the production build does.
  resolve: { alias: { '@shared/frlg-controller-options': fileURLToPath(new URL('./shared/frlg-controller-options.cjs', import.meta.url)) } },
  server: {
    port: 5173,
    strictPort: true,
    // Local runtime installs and packaged releases do not participate in HMR.
    watch: { ignored: ['**/.deps/**', '**/release/**'] },
  },
  // Packaged Chromium license pages under release/ are not application entries.
  optimizeDeps: { include: ['@shared/frlg-controller-options'], entries: ['index.html'] },
  build: { outDir: 'dist' },
});
