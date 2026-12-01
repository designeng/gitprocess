import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

const backend = process.env.GITPROCESS_ADDR ?? '127.0.0.1:7878'

export default defineConfig({
  plugins: [react()],
  server: {
    port: Number(process.env.GITPROCESS_UI_PORT ?? 5317),
    strictPort: true,
    // The agent edits files under .prviz/ and backend/ all the time; don't reload for those.
    watch: { ignored: ['**/.prviz/**', '**/backend/**'] },
    proxy: {
      '/api': `http://${backend}`,
      '/ws': { target: `ws://${backend}`, ws: true },
    },
  },
})
