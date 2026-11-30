import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  base: './',
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    // Local runtime installs and packaged releases do not participate in HMR.
    watch: { ignored: ['**/.deps/**', '**/release/**'] },
  },
  // Packaged Chromium license pages under release/ are not application entries.
  optimizeDeps: { entries: ['index.html'] },
  build: { outDir: 'dist' },
});
