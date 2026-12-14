import { copyFileSync, mkdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig, type Plugin } from 'vite'
import dts from 'vite-plugin-dts'
import solidPlugin from 'vite-plugin-solid'

const rootDir = dirname(fileURLToPath(import.meta.url))

function copyStylesPlugin(): Plugin {
  return {
    name: 'kxed-solid-copy-styles',
    closeBundle() {
      const distDir = resolve(rootDir, 'dist')
      mkdirSync(distDir, { recursive: true })
      copyFileSync(resolve(rootDir, 'src/styles.css'), resolve(distDir, 'styles.css'))
    },
  }
}

export default defineConfig(({ mode }) => {
  const isSsrTarget = mode === 'ssr'
  return {
    plugins: [
      solidPlugin(
        isSsrTarget
          ? { ssr: true, solid: { generate: 'ssr', hydratable: true } }
          : undefined,
      ),
      ...(!isSsrTarget
        ? [
            dts({
              entryRoot: 'src',
              tsconfigPath: './tsconfig.json',
              include: ['src/**/*.ts', 'src/**/*.tsx'],
            }),
            copyStylesPlugin(),
          ]
        : []),
    ],
    build: {
      emptyOutDir: !isSsrTarget,
      ssr: isSsrTarget ? resolve(rootDir, 'src/index.ts') : false,
      lib: {
        entry: resolve(rootDir, 'src/index.ts'),
        formats: ['es'],
        fileName: () => (isSsrTarget ? 'server.js' : 'index.js'),
      },
      sourcemap: true,
      rollupOptions: {
        external: ['solid-js', 'solid-js/web', 'solid-js/store'],
        ...(isSsrTarget ? { output: { entryFileNames: 'server.js' } } : {}),
      },
    },
  }
})
