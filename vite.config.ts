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
  optimizeDeps: { include: ['@shared/frlg-controller-options'] },
  server: { port: 5173, strictPort: true },
  build: { outDir: 'dist' },
});
