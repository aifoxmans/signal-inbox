import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/ws': {target:'http://localhost:8080', ws:true},
      '/socket.io': {target:'http://localhost:8080',ws:true},
      '/api': 'http://localhost:8080',
      '/onebot': { target: 'http://localhost:8080', ws: true },
      '/healthz': 'http://localhost:8080',
    },
  },
  build: { chunkSizeWarningLimit: 800 },
});
