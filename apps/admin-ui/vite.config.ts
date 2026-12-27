import react from '@vitejs/plugin-react'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [react()],
  // The control role's default admin address; ADMIN_TARGET names another one, for example an SSH tunnel to
  // another computer's. The `Host` stays as the browser sent it, so that it matches the `Origin`, which the
  // server checks.
  server: { proxy: { '/api': { target: process.env.ADMIN_TARGET ?? `http://127.0.0.1:${process.env.FAKE_PORT ?? 8110}`, changeOrigin: false } } },
  test: { environment: 'jsdom' },
})
