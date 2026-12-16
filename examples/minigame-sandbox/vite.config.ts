import { resolve } from 'node:path'
import { defineConfig } from 'vite'
import solid from '@solidjs/vite-plugin'

export default defineConfig({
  base: './',
  plugins: [solid()],
  resolve: {
    dedupe: ['solid-js', '@solidjs/web', 'pixi.js'],
  },
  build: {
    target: 'chrome100',
    rollupOptions: {
      input: {
        host: resolve(import.meta.dirname, 'host.html'),
        game: resolve(import.meta.dirname, 'game.html'),
      },
    },
  },
})
