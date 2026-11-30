import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  base: './',
  plugins: [react()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  // Packaged Chromium license pages under release/ are not application entries.
  optimizeDeps: { entries: ['index.html'] },
  build: { outDir: 'dist' },
});
