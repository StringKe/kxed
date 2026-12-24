import { defineConfig } from 'vitest/config'

export default defineConfig({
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
    environment: 'node',
    include: ['tests/**/*.test.ts'],
    server: {
      deps: {
        inline: [/solid-js/, /@solidjs\//, /@kxed\/solid/, /@kxed\/fluent/, /@kxed\/game-core/],
      },
    },
  },
})
