import { defineConfig } from 'vitest/config'
import solidPlugin from '@solidjs/vite-plugin'

export default defineConfig({
  plugins: [solidPlugin()],
  resolve: {
    conditions: ['development', 'browser'],
    dedupe: ['solid-js', '@solidjs/web'],
  },
  test: {
    environment: 'jsdom',
    include: ['tests/**/*.test.{ts,tsx}'],
    server: {
      deps: {
        inline: [/solid-js/, /@solidjs\//, /@kxed\/fluent/, /@kxed\/game-core/],
      },
    },
  },
})
