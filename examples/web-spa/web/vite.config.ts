import { defineConfig } from 'vite'
import { kxed } from './kxed-vite.ts'

export default defineConfig({
  plugins: [
    kxed({
      backend: {
        cwd: '../../..',
        package: 'kxed-example-web-spa',
        watch: ['examples/web-spa/src', 'examples/web-spa/Cargo.toml', 'Cargo.lock'],
        watchConfig: ['examples/web-spa/config', 'examples/web-spa/.env'],
      },
      proxy: {
        prefixes: ['/_rpc', '/api'],
      },
    }),
  ],
})
