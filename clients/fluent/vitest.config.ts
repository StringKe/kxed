import solidPlugin from '@solidjs/vite-plugin'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [solidPlugin()],
  resolve: {
    conditions: ['browser', 'development'],
    dedupe: ['solid-js', '@solidjs/web'],
  },
  ssr: {
    resolve: {
      conditions: ['browser', 'development'],
    },
  },
  test: {
    include: ['tests/**/*.test.{ts,tsx}'],
    environment: 'node',
    server: {
      deps: {
        inline: [/solid-js/, /@solidjs\//],
      },
    },
  },
})
