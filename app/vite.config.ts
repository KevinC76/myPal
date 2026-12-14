import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'

// Dev: proxy /api to the running agent and add its per-install token.
const home = process.env.MYPAL_HOME ?? join(homedir(), 'Library/Application Support/mypal')
const token = () => {
  try { return readFileSync(join(home, 'api-token'), 'utf8').trim() } catch { return '' }
}
const agent = `http://127.0.0.1:${process.env.MYPAL_PORT ?? '7410'}`

export default defineConfig({
  plugins: [vue()],
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      '/api': {
        target: agent,
        configure: (proxy) => proxy.on('proxyReq', (req) => {
          req.setHeader('x-mypal-token', token())
          req.setHeader('host', '127.0.0.1')
        }),
      },
    },
  },
})
