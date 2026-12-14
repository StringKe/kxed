import { copyFileSync, mkdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig, type Plugin } from 'vite'
import dts from 'vite-plugin-dts'
import solidPlugin from 'vite-plugin-solid'

const rootDir = dirname(fileURLToPath(import.meta.url))

function copyStylesPlugin(): Plugin {
  return {
    name: 'kxed-game-web-copy-styles',
    closeBundle() {
      const distDir = resolve(rootDir, 'dist')
      mkdirSync(distDir, { recursive: true })
      copyFileSync(resolve(rootDir, 'src/styles.css'), resolve(distDir, 'styles.css'))
    },
  }
}

export default defineConfig({
  plugins: [
    solidPlugin(),
    dts({
      entryRoot: 'src',
      tsconfigPath: './tsconfig.json',
      include: ['src/**/*.ts', 'src/**/*.tsx'],
    }),
    copyStylesPlugin(),
  ],
  build: {
    lib: {
      entry: resolve(rootDir, 'src/index.ts'),
      formats: ['es'],
      fileName: () => 'index.js',
    },
    sourcemap: true,
    rollupOptions: {
      external: [
        'solid-js',
        'solid-js/web',
        'solid-js/store',
        '@kxed/solid',
        '@kxed/game-core',
        '@kxed/game-pixi',
      ],
    },
  },
})
