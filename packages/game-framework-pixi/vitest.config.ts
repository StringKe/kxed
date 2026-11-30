import { defineConfig } from 'vitest/config'

const coreEntry = decodeURIComponent(new URL('../game-framework-core/src/index.ts', import.meta.url).pathname)
const solidEntry = decodeURIComponent(new URL('./node_modules/solid-js/dist/dev.js', import.meta.url).pathname)
const solidStoreEntry = decodeURIComponent(new URL('./node_modules/solid-js/store/dist/dev.js', import.meta.url).pathname)

export default defineConfig({
  resolve: {
    alias: {
      '@stringke/game-framework-core': coreEntry,
      'solid-js/store': solidStoreEntry,
      'solid-js': solidEntry,
    },
    dedupe: ['solid-js'],
    conditions: ['browser', 'development'],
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
        inline: [/solid-js/],
      },
    },
  },
})
