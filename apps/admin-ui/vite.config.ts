import react from '@vitejs/plugin-react'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [react()],
  // The control role's default admin address. The `Host` stays as the browser sent it, so that it
  // matches the `Origin`, which the server checks.
  server: { proxy: { '/api': { target: 'http://127.0.0.1:8110', changeOrigin: false } } },
  test: { environment: 'jsdom' },
})
