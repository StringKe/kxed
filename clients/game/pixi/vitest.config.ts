import { defineConfig } from 'vitest/config'

export default defineConfig({
  resolve: {
    conditions: ['browser', 'development'],
    dedupe: ['solid-js', 'solid-js/web', 'solid-js/store'],
  },
  ssr: {
    resolve: {
      conditions: ['browser', 'development'],
    },
  },
  test: {
    environment: 'node',
    include: ['tests/**/*.test.ts'],
    server: {
      deps: {
        inline: [/solid-js/, /@kxed\/solid/, /@kxed\/game-core/],
      },
    },
  },
})
